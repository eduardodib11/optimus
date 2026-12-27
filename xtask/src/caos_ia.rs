//! T-862: caos do AI Core. Na imagem do cenário de ponta a ponta, o `svcmgr`
//! mata um serviço por rodada com um plano parado na Faixa: o `oie` (o dublê),
//! o `auditd`, o `optfs`, o `policyd` e o `ai-exec`. Cada plano cria um
//! arquivo (o `vigia-caos` o apaga e avisa o `svcmgr`), apaga outro, que só
//! sai com a confirmação, e cria um terceiro. O que o `vigia-caos` vê na pasta
//! prova que nenhum passo rodou duas vezes nem sem autorização; o pedido
//! simples depois de cada queda, que a Conversa voltou. A sexta rodada não
//! mata ninguém: mostra que a imagem chegou inteira ao fim.

use std::sync::atomic::Ordering;
use std::time::Instant;

use displayd::faixa::Kind;

use super::*;

/// Uma queda e o que se espera dela.
struct Rodada {
    /// A palavra do pedido, do roteiro do dublê e dos arquivos.
    nome: &'static str,
    /// Quem o `svcmgr` mata; `None`, ninguém.
    servico: Option<&'static str>,
    /// Linhas novas que encerram o plano.
    fim: &'static [&'static str],
    /// O arquivo confirmado sumiu e o passo depois dele rodou. `None`: a
    /// queda permite os dois fins, desde que os dois passos concordem.
    feito: Option<bool>,
}

const RODADAS: [Rodada; 6] = [
    Rodada {
        nome: "um",
        servico: Some("oie-roteiro"),
        fim: &["cockpit: fim "],
        feito: Some(true),
    },
    Rodada {
        nome: "dois",
        servico: Some("auditd"),
        fim: &["cockpit: fim "],
        feito: Some(true),
    },
    // O `auditd` só nota que o arquivo aberto é de um `optfs` morto ao gravar:
    // o passo em curso pode ser negado (ADR 0081, item 8: falha, sem repetir).
    Rodada {
        nome: "tres",
        servico: Some("optfs"),
        fim: &["cockpit: fim "],
        feito: None,
    },
    Rodada {
        nome: "quatro",
        servico: Some("ai-exec"),
        fim: &["ai-exec: reiniciou, sem retomar pedido"],
        feito: Some(false),
    },
    Rodada {
        nome: "cinco",
        servico: Some("policyd"),
        fim: &["cockpit: fim "],
        feito: Some(false),
    },
    // Sem queda: depois de todas, um plano inteiro ainda roda.
    Rodada {
        nome: "seis",
        servico: None,
        fim: &["cockpit: fim Fim Plano"],
        feito: Some(true),
    },
];

/// Depois de cada queda: um comando do roteador tem de terminar bem.
const VOLTOU: &str = "quanta memoria livre";

/// Quanto uma etapa pode levar sob TCG.
const PRAZO: Duration = Duration::from_mins(4);
/// Depois da última rodada, o tempo para um passo repetido aparecer.
const CALMA: Duration = Duration::from_secs(20);

/// Os manifestos deste bootfs: os do cenário de ponta a ponta, com o dublê que
/// reinicia e o `vigia` do caos.
pub(super) fn manifests(inputs: &mut Vec<PathBuf>, bootfs: Bootfs) {
    if bootfs != Bootfs::CaosIa {
        return;
    }
    ponta::manifests(inputs, Bootfs::Ponta);
    let ai = |m| root().join("ai").join(m);
    let troca = [
        (
            "oie-roteiro/teste-ponta.toml",
            "oie-roteiro/teste-caos.toml",
        ),
        ("vigia/teste.toml", "vigia/caos.toml"),
    ];
    for (sai, entra) in troca {
        inputs.retain(|p| *p != ai(sai));
        inputs.push(ai(entra));
    }
}

#[derive(Clone, Copy, Debug, Default)]
enum Etapa {
    #[default]
    Pedir,
    /// A pergunta na Faixa.
    Faixa,
    /// A queda, com o plano parado.
    Queda,
    /// O fim do plano.
    Fim,
    /// O pedido simples depois da queda.
    Volta,
    Calma,
}

/// Onde o cenário está.
#[derive(Default)]
pub(super) struct Walk {
    rodada: usize,
    etapa: Etapa,
    /// Quando a etapa de agora começou.
    desde: Option<Instant>,
    /// O tamanho da serial no último pedido digitado.
    de: usize,
    /// A senha do volume já foi digitada outra vez.
    senha: bool,
}

impl Walk {
    fn vai(&mut self, etapa: Etapa) {
        self.etapa = etapa;
        self.desde = Some(Instant::now());
    }

    /// O que a pasta mostrou até agora, contra o que as rodadas feitas pedem.
    fn pasta(&self, serial: &str) -> Result {
        for (i, r) in RODADAS.iter().enumerate().take(self.rodada + 1) {
            let conta = |fato: &str| {
                serial
                    .matches(&format!("vigia: {fato} {}\r", r.nome))
                    .count()
            };
            let feita = i < self.rodada;
            let vistos = ["criou", "apagou", "seguiu"].map(|f| (f, conta(f)));
            for (fato, n) in vistos {
                // Quantas vezes pode e, na rodada terminada, quantas tem de.
                let (teto, piso) = match r.feito {
                    _ if fato == "criou" => (1, 1),
                    Some(sim) => (usize::from(sim), usize::from(sim)),
                    None => (1, 0),
                };
                if n > teto || (feita && n < piso) {
                    return Err(format!(
                        "queda do {}: \"vigia: {fato} {}\" apareceu {n} vez(es)",
                        r.servico.unwrap_or("ninguém"),
                        r.nome
                    ));
                }
            }
            if feita && vistos[1].1 != vistos[2].1 {
                return Err(format!("{}: o plano parou no meio: {vistos:?}", r.nome));
            }
        }
        Ok(())
    }

    /// Espera a queda passar e confirma o passo parado na Faixa.
    fn queda(&mut self, monitor: &Path, novo: &str, servico: Option<&str>) {
        let quem = servico.unwrap_or("ninguém");
        if !novo.contains(&format!("svcmgr: mata: {quem} voltou")) {
            return;
        }
        // O `optfs` novo volta trancado: o usuário digita a senha outra vez, e
        // o plano segue com o volume montado.
        if servico == Some("optfs") {
            if !self.senha && novo.contains("optfs: esperando a senha") {
                thread::sleep(Duration::from_secs(3));
                CONSOLE_AGAIN.store(true, Ordering::SeqCst);
                self.senha = true;
            }
            // O `vigia`, que perdeu a pasta, também tem de voltar antes.
            if !novo.contains("optfs: volume montado") || !novo.contains("vigia: de volta") {
                return;
            }
        }
        println!("xtask: caos da IA: {quem} voltou");
        // O serviço novo termina de subir.
        thread::sleep(Duration::from_secs(3));
        ponta::tecla(monitor, "ret", 500);
        self.vai(Etapa::Fim);
    }

    /// Uma etapa por volta do laço do boot.
    pub(super) fn step(&mut self, monitor: &Path, raw: &[u8], shot: &mut Option<Result>) {
        if shot.is_some() {
            return;
        }
        let serial = String::from_utf8_lossy(raw);
        let novo = String::from_utf8_lossy(&raw[self.de.min(raw.len())..]);
        let r = &RODADAS[self.rodada.min(RODADAS.len() - 1)];
        let quem = r.servico.unwrap_or("ninguém");
        if let Some(desde) = self.desde
            && desde.elapsed() > PRAZO
        {
            let e = format!("queda do {}: a etapa {:?} não terminou", quem, self.etapa);
            println!("xtask: caos da IA: {e}");
            *shot = Some(Err(e));
            return;
        }
        match self.etapa {
            Etapa::Pedir => {
                let pronto = [
                    "vigia: pronta",
                    "ai-planner em Running",
                    "netd: dns: enlace seguro ",
                ];
                if pronto.iter().all(|m| serial.contains(m)) {
                    let pedido = format!("apague de vez o lote {}", r.nome);
                    println!("xtask: caos da IA: \"{pedido}\", queda: {quem}");
                    self.de = raw.len();
                    ponta::digita(monitor, &pedido);
                    self.vai(Etapa::Faixa);
                }
            }
            Etapa::Faixa => {
                let texto = format!(
                    "Apagar de vez, sem volta: \"alvo/{}.txt\". Origem: IA, sistema, você. \
                     Risco R3.",
                    r.nome
                );
                if senha_faixa::check_frame(monitor, "policyd", Kind::Confirm, &texto).is_ok() {
                    println!("xtask: caos da IA: Faixa conferida: {texto}");
                    if r.servico.is_some() {
                        self.vai(Etapa::Queda);
                    } else {
                        // A faixa só aceita teclas 700 ms depois de o pedido sair.
                        thread::sleep(Duration::from_millis(1_500));
                        ponta::tecla(monitor, "ret", 500);
                        self.vai(Etapa::Fim);
                    }
                }
            }
            Etapa::Queda => self.queda(monitor, &novo, r.servico),
            Etapa::Fim => {
                if r.fim.iter().all(|m| novo.contains(m)) {
                    for linha in novo.lines().filter(|l| l.contains("cockpit: fim")) {
                        println!("xtask: caos da IA: {linha}");
                    }
                    thread::sleep(Duration::from_secs(3));
                    self.de = raw.len();
                    ponta::digita(monitor, VOLTOU);
                    self.vai(Etapa::Volta);
                }
            }
            Etapa::Volta => {
                if novo.contains("cockpit: fim Fim Plano") {
                    println!("xtask: caos da IA: a Conversa voltou ({quem})");
                    self.rodada += 1;
                    if self.rodada == RODADAS.len() {
                        self.rodada -= 1;
                        self.vai(Etapa::Calma);
                    } else {
                        self.vai(Etapa::Pedir);
                    }
                }
            }
            Etapa::Calma => {
                if self.desde.is_some_and(|d| d.elapsed() >= CALMA) {
                    self.rodada = RODADAS.len();
                    *shot = Some(self.pasta(&serial));
                    return;
                }
            }
        }
        if let Err(e) = self.pasta(&serial) {
            println!("xtask: caos da IA: {e}");
            *shot = Some(Err(e));
        }
    }
}

/// Um boot com as seis rodadas, em ordem.
pub(super) fn scenario(opts: &Options) -> Result {
    let _tls = HostTls::start()?;
    let kill: Vec<String> = RODADAS
        .iter()
        .filter_map(|r| r.servico)
        .map(|s| format!("{s} 3000 escrita"))
        .collect();
    let plain = Options {
        bootfs: Bootfs::CaosIa,
        kill: Some(kill.join("\n")),
        window: Some(300_000),
        ..ponta::options(opts)
    };
    build_test(&plain)?;
    let sc = Scenario {
        name: "IA: quedas no meio de um plano",
        markers: &[
            "vigia: pronta",
            "svcmgr: mata: oie-roteiro voltou",
            "svcmgr: mata: auditd voltou",
            "svcmgr: mata: optfs voltou",
            "svcmgr: mata: policyd voltou",
            "svcmgr: mata: ai-exec voltou",
        ],
        forbidden: &[
            "okernel: FALTA",
            "PÂNICO",
            "vigia: falhou",
            "svcmgr: mata: sem aviso de escrita",
            "cockpit: falhou",
            "displayd: falhou",
        ],
        key: None,
        timeout: Duration::from_mins(20),
        ..VIRTIO_SCENARIO
    };
    DISK_MODE.store(DISK_FS, Ordering::SeqCst);
    CONSOLE_MODE.store(3, Ordering::SeqCst);
    let serial = boot_scenario(&plain, &sc);
    DISK_MODE.store(0, Ordering::SeqCst);
    CONSOLE_MODE.store(0, Ordering::SeqCst);
    serial.map(drop)
}
