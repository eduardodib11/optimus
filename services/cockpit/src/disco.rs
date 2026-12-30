//! O `guardado` no volume (T-919): a pasta `/data/cockpit` do `optfs`, lida
//! quando o volume abre e gravada quando algo muda. São dois arquivos que se
//! revezam, porque o `rename` não sobrescreve: uma gravação pela metade deixa o
//! outro inteiro.

use alloc::vec::Vec;

use cockpit::guardado::{self, Guardado, MAX_ARQUIVO};
use cockpit::modo::Cockpit;
use ostd::kabi::{Error, Handle, ObjectType, Rights};
use ostd::svc::Session;
use ostd::time::now_ns;
use ostd::vm::{Mapping, SELF};

use crate::fs_cliente::{DirectoryCliente, FileCliente, FsError};
use crate::hud;

/// Onde fica a região que o `optfs` lê e escreve.
const DISCO_VA: u64 = 0x36_0000_0000;
const REGIAO: u32 = 64 * 1024;
const NOMES: [&str; 2] = ["estado.0", "estado.1"];
/// Quanto esperar cada chamada: a tela não pode parar.
const CHAMADA_NS: u64 = 2_000_000_000;
/// Quanto esperar a sondagem, repetida enquanto o volume não abre: o `optfs`
/// pode estar procurando a partição e não atender.
const SONDA_NS: u64 = 100_000_000;
/// Entre duas leituras ou gravações, e depois de uma falha.
const INTERVALO_NS: u64 = 1_000_000_000;
const FALHA_NS: u64 = 5_000_000_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Falha {
    /// Volume trancado ou chamada que não voltou: tenta depois.
    Depois,
    /// O `optfs` que deu a pasta morreu.
    Morta,
}

fn resposta<T>(r: Result<Result<T, FsError>, Error>) -> Result<Result<T, FsError>, Falha> {
    match r {
        Ok(Err(e)) if e == FsError::Locked => Err(Falha::Depois),
        Ok(r) => Ok(r),
        Err(Error::InvalidHandle) => Err(Falha::Morta),
        Err(_) => Err(Falha::Depois),
    }
}

fn movimento(reduzido: bool) -> &'static str {
    if reduzido { "reduzido" } else { "normal" }
}

/// A região emprestada ao `optfs`.
struct Regiao {
    obj: Handle,
    map: Mapping,
}

pub struct Disco {
    pasta: Option<Handle>,
    quota: Handle,
    regiao: Option<Regiao>,
    /// O que está no disco; `None` se difere do que há na tela.
    salvo: Option<Guardado>,
    lido: bool,
    geracao: u64,
    proximo: u64,
    /// O `optfs` já respondeu: só então um endpoint inválido é queda dele.
    respondeu: bool,
}

fn prazo() -> u64 {
    now_ns().saturating_add(CHAMADA_NS)
}

impl Disco {
    /// Sem a `fs:dir:` no descritor, nada é guardado.
    pub fn new(s: &Session, quota: Handle) -> Self {
        let pasta = s.boot.folder(crate::hash(b"/data/cockpit"));
        Self {
            pasta: pasta.map(Handle::from_raw),
            quota,
            regiao: None,
            salvo: None,
            lido: false,
            geracao: 0,
            proximo: 0,
            respondeu: false,
        }
    }

    fn regiao(&mut self) -> Result<&mut Regiao, Falha> {
        if self.regiao.is_none() {
            let bytes = u64::from(REGIAO);
            let obj = ostd::cap::create(self.quota, ObjectType::MemoryObject, bytes)
                .map_err(|_| Falha::Depois)?;
            let map = Mapping::new(SELF, obj, DISCO_VA, bytes, ostd::kabi::vm::WRITE)
                .map_err(|_| Falha::Depois)?;
            self.regiao = Some(Regiao { obj, map });
        }
        self.regiao.as_mut().ok_or(Falha::Depois)
    }

    /// Abre `nome` com a região ligada, faz `f` e fecha.
    fn com_arquivo<T>(
        &mut self,
        s: &mut Session,
        pasta: &DirectoryCliente,
        nome: &str,
        f: impl FnOnce(&mut Session, &FileCliente, &mut Mapping) -> Result<T, Falha>,
    ) -> Result<T, Falha> {
        let regiao = self.regiao()?;
        let ep = resposta(pasta.open(&mut s.buffer, nome))?.map_err(|_| Falha::Depois)?;
        let arquivo = FileCliente { ep, prazo: prazo() };
        let rw = Rights::MAP | Rights::READ | Rights::WRITE;
        let feito = ostd::cap::mint(regiao.obj, rw, 0, None)
            .map_err(|_| Falha::Depois)
            .and_then(|copia| {
                let ligada = arquivo.attach(&mut s.buffer, copia, REGIAO);
                let _ = ostd::cap::delete(copia);
                resposta(ligada)?.map_err(|_| Falha::Depois)?;
                f(s, &arquivo, &mut regiao.map)
            });
        let _ = arquivo.close(&mut s.buffer);
        let _ = ostd::cap::delete(ep);
        feito
    }

    /// Os bytes de `nome`; vazio se ele não existe.
    fn ler(&mut self, s: &mut Session, ep: Handle, nome: &str) -> Result<Vec<u8>, Falha> {
        let sonda = now_ns().saturating_add(SONDA_NS);
        let pasta = DirectoryCliente { ep, prazo: sonda };
        let tamanho = match resposta(pasta.stat(&mut s.buffer, nome))? {
            Ok(st) => usize::try_from(st.size).unwrap_or(0),
            Err(e) if e == FsError::NotFound => 0,
            Err(_) => return Err(Falha::Depois),
        };
        self.respondeu = true;
        if tamanho == 0 || tamanho > MAX_ARQUIVO {
            return Ok(Vec::new());
        }
        let pasta = DirectoryCliente { ep, prazo: prazo() };
        self.com_arquivo(s, &pasta, nome, |s, arquivo, map| {
            let mut tudo = Vec::with_capacity(tamanho);
            while tudo.len() < tamanho {
                let lidos = resposta(arquivo.read(&mut s.buffer, tudo.len() as u64, REGIAO))?
                    .map_err(|_| Falha::Depois)?;
                let parte = map.bytes().get(..lidos as usize).filter(|p| !p.is_empty());
                tudo.extend_from_slice(parte.ok_or(Falha::Depois)?);
            }
            Ok(tudo)
        })
    }

    fn gravar(
        &mut self,
        s: &mut Session,
        ep: Handle,
        nome: &str,
        dados: &[u8],
    ) -> Result<(), Falha> {
        let pasta = DirectoryCliente { ep, prazo: prazo() };
        match resposta(pasta.create(&mut s.buffer, nome))? {
            Ok(()) => {}
            Err(e) if e == FsError::Exists => {}
            Err(_) => return Err(Falha::Depois),
        }
        self.respondeu = true;
        self.com_arquivo(s, &pasta, nome, |s, arquivo, map| {
            resposta(arquivo.truncate(&mut s.buffer, 0))?.map_err(|_| Falha::Depois)?;
            for (i, parte) in dados.chunks(REGIAO as usize).enumerate() {
                let destino = map.bytes_mut().and_then(|b| b.get_mut(..parte.len()));
                destino.ok_or(Falha::Depois)?.copy_from_slice(parte);
                let onde = i as u64 * u64::from(REGIAO);
                let len = u32::try_from(parte.len()).map_err(|_| Falha::Depois)?;
                resposta(arquivo.write(&mut s.buffer, onde, len))?.map_err(|_| Falha::Depois)?;
            }
            Ok(())
        })
    }

    /// Lê o que foi guardado, uma vez; depois grava o que mudar. `true` se a
    /// tela mudou. Se o `optfs` que deu a pasta morreu, o `cockpit` sai: o
    /// `svcmgr` o parte de novo, com a pasta outra vez.
    pub fn passo(
        &mut self,
        s: &mut Session,
        cockpit: &mut Cockpit,
        hud: &mut hud::Servidor,
    ) -> bool {
        let Some(ep) = self.pasta else {
            return false;
        };
        if now_ns() < self.proximo {
            return false;
        }
        if self.lido
            && self
                .salvo
                .as_ref()
                .is_some_and(|g| !hud.mudou_desde(cockpit, g))
        {
            return false;
        }
        let feito = if self.lido {
            self.guardar(s, ep, cockpit, hud).map(|()| false)
        } else {
            self.carregar(s, ep, cockpit, hud)
        };
        match feito {
            Ok(mudou) => {
                self.proximo = now_ns().saturating_add(INTERVALO_NS);
                mudou
            }
            Err(Falha::Morta) if self.respondeu => {
                ostd::debug::print("cockpit: a pasta morreu: parte de novo");
                ostd::thread::exit()
            }
            Err(_) => {
                let espera = if self.lido { FALHA_NS } else { INTERVALO_NS };
                self.proximo = now_ns().saturating_add(espera);
                false
            }
        }
    }

    fn carregar(
        &mut self,
        s: &mut Session,
        ep: Handle,
        cockpit: &mut Cockpit,
        hud: &mut hud::Servidor,
    ) -> Result<bool, Falha> {
        let mut vale: Option<(u64, Guardado)> = None;
        for nome in NOMES {
            if let Some(lido) = guardado::decodificar(&self.ler(s, ep, nome)?)
                && vale.as_ref().is_none_or(|v| lido.0 > v.0)
            {
                vale = Some(lido);
            }
        }
        self.lido = true;
        let intocado = !cockpit.movimento.escolhido
            && cockpit.atalhos.is_empty()
            && cockpit.fixados.is_empty();
        let mudou = vale.is_some();
        if let Some((geracao, g)) = vale {
            self.geracao = geracao;
            hud.repor(cockpit.repor(geracao, g));
            ostd::debug::print_fmt(format_args!(
                "cockpit: lido: {} fixados {} atalhos movimento {}",
                cockpit.fixados.len(),
                cockpit.atalhos.len(),
                movimento(cockpit.movimento.reduzido)
            ));
        }
        self.salvo = intocado.then(|| hud.a_guardar(cockpit));
        Ok(mudou)
    }

    fn guardar(
        &mut self,
        s: &mut Session,
        ep: Handle,
        cockpit: &Cockpit,
        hud: &hud::Servidor,
    ) -> Result<(), Falha> {
        let g = hud.a_guardar(cockpit);
        let geracao = self.geracao + 1;
        let nome = NOMES[usize::from(geracao % 2 == 1)];
        self.gravar(s, ep, nome, &guardado::codificar(geracao, &g))?;
        self.geracao = geracao;
        ostd::debug::print_fmt(format_args!(
            "cockpit: gravado: {} fixados {} atalhos movimento {}",
            g.paineis.len(),
            g.atalhos.len(),
            movimento(g.reduzido)
        ));
        self.salvo = Some(g);
        Ok(())
    }
}
