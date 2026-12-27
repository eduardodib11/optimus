//! O que o `ai-exec` pede ao resto do sistema. O `main.rs` liga aos serviços;
//! os testes põem um mundo falso no lugar.

use alloc::string::String;
use alloc::vec::Vec;

use ai_memory::fio::MemorySettings;

use auditd::acoes::Fim;
use catalogo::Ferramenta;
use oai::servidor::AiError;
use ops::Labels;

/// Um passo que precisa da resposta do `policyd`.
#[derive(Clone, Copy, Debug)]
pub struct Passo<'a> {
    /// O pedido do usuário.
    pub numero: u32,
    /// A ferramenta.
    pub ferramenta: &'a str,
    /// O corpo da chamada, com `auth` em zero.
    pub corpo: &'a [u8],
    /// Uma etiqueta por parâmetro do plano.
    pub etiquetas: &'a [u8],
    /// A etiqueta do contexto.
    pub contexto: u8,
}

/// A autorização de um passo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bilhete {
    /// O número; zero em R0 e R1.
    pub auth: u64,
    /// A Faixa ainda espera o usuário.
    pub esperando: bool,
}

/// Por que o `policyd` não autorizou.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Negativa {
    /// O `Denial` do contrato.
    Negado(u8),
    /// Ele não respondeu: o passo não acontece (ADR 0086, item 7).
    ForaDoAr,
}

impl Negativa {
    /// O que o usuário lê.
    #[must_use]
    pub const fn motivo(self) -> &'static str {
        match self {
            Self::ForaDoAr => "a política de segurança não respondeu",
            // Na ordem do `enum Denial` de `policy.oidl`.
            Self::Negado(0) => "a política não conhece esta ferramenta",
            Self::Negado(1) => "a política recusou os argumentos",
            Self::Negado(2) => "uma regra do sistema proíbe",
            Self::Negado(3) => "você não autorizou",
            Self::Negado(4) => "já houve confirmações demais",
            Self::Negado(5) => "não há como pedir a sua confirmação na tela",
            Self::Negado(6) => "o registro de auditoria não está disponível",
            Self::Negado(7) => "outra confirmação ainda está aberta",
            Self::Negado(_) => "a autorização não vale mais",
        }
    }
}

/// Por que uma ferramenta não respondeu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Queda {
    /// O pedido não chegou a sair.
    Ausente,
    /// O pedido saiu e a resposta não veio: pode ter acontecido.
    SemResposta,
}

/// Um processo com modelo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modelo {
    /// O `ai-planner`.
    Planejador,
    /// O `ai-reader`.
    Leitor,
}

/// O que um modelo tem a fazer.
#[derive(Clone, Copy, Debug)]
pub enum Trabalho<'a> {
    /// `Planner.planejar`, com o contexto no formato de `oai::contexto`.
    Planejar(&'a [u8]),
    /// `Leitor.extrair`.
    Extrair {
        /// A posição em `ops::SCHEMAS`, a mesma do contrato.
        esquema: usize,
        /// O texto.
        fonte: &'a str,
        /// Só no esquema `Resposta`.
        pergunta: &'a str,
    },
}

/// O que há no anel de um modelo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Evento {
    /// Um registro (`oai::anel`): o tipo e a carga.
    Registro(u16, Vec<u8>),
    /// Nada por ora.
    Nada,
    /// O serviço caiu ou o anel não presta.
    Caiu,
}

/// O que o `optfs` disse de um `Files.undo`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Volta {
    /// A pasta voltou.
    Feita,
    /// O snapshot não existe mais (venceu, saiu da fila ou a memória foi
    /// apagada).
    Sumiu,
    /// Recusado por outro motivo, como o volume trancado.
    Recusada,
}

/// Maior episódio (`Memory.record`, `string<3968>`).
pub const MAX_EPISODIO: usize = 3968;

/// O resto do sistema.
pub trait Mundo {
    /// Relógio monotônico, em nanossegundos.
    fn agora(&mut self) -> u64;
    /// O dia de hoje, em dias desde 1970-01-01; `None` sem relógio certo.
    fn hoje(&mut self) -> Option<i32>;
    /// Espera até `ns`, ou menos se algo acontecer.
    fn dorme(&mut self, ns: u64);
    /// O usuário cancelou o pedido em curso?
    fn cancelado(&mut self) -> bool;

    /// `Policy.authorize`.
    ///
    /// # Errors
    ///
    /// [`Negativa`].
    fn autoriza(&mut self, passo: &Passo<'_>) -> Result<Bilhete, Negativa>;
    /// `Policy.status`.
    ///
    /// # Errors
    ///
    /// [`Negativa`].
    fn situacao(&mut self, auth: u64) -> Result<Bilhete, Negativa>;
    /// `Files.snapshot`: o `optfs` guarda a pasta do usuário, para o plano
    /// poder ser desfeito. Devolve o número do snapshot.
    ///
    /// # Errors
    ///
    /// [`Queda`], também quando ele recusa.
    fn retrato(&mut self) -> Result<u64, Queda>;
    /// `Files.undo`: a pasta do usuário volta a ser a do snapshot `id`.
    ///
    /// # Errors
    ///
    /// [`Queda`].
    fn desfaz(&mut self, id: u64) -> Result<Volta, Queda>;
    /// Chama a ferramenta; devolve o rótulo e deixa o corpo da resposta em
    /// `saida`.
    ///
    /// # Errors
    ///
    /// [`Queda`].
    fn chama(
        &mut self,
        f: &'static Ferramenta,
        corpo: &[u8],
        saida: &mut Vec<u8>,
    ) -> Result<u64, Queda>;
    /// `Memory.settings`: o que vale hoje e quantas conversas o prazo de
    /// `dias` apagaria (ADR 0098).
    ///
    /// # Errors
    ///
    /// [`Queda`].
    fn ajustes(&mut self, dias: u32) -> Result<MemorySettings, Queda>;
    /// Grava no `auditd` como terminou o passo que chamou `ferramenta`
    /// (T-885). `hash` é o do corpo com `auth` em zero.
    fn anota(&mut self, ferramenta: &'static str, etiquetas: u8, hash: [u8; 32], fim: Fim);

    /// Entrega um trabalho a um modelo; a resposta vem por [`Mundo::evento`].
    ///
    /// # Errors
    ///
    /// Os do serviço; `Unavailable` se ele não está no ar.
    fn inicia(&mut self, numero: u32, trabalho: Trabalho<'_>) -> Result<(), AiError>;
    /// O próximo registro do anel de um modelo.
    fn evento(&mut self, de: Modelo) -> Evento;
    /// Pede a um modelo que pare; o `FIM` ainda vem pelo anel.
    fn interrompe(&mut self, de: Modelo, numero: u32);
    /// Larga o anel de um modelo que não encerrou: o que ele ainda escrever
    /// não pode aparecer no pedido seguinte.
    fn larga(&mut self, de: Modelo);

    /// `Hud.mostrar`. Sem `cockpit`, o pedido segue.
    fn mostra(&mut self, spec: &str);
    /// `Hud.fechar`.
    fn fecha(&mut self, id: &str);
    /// Passa a aceitar a resposta do formulário `id`.
    fn pergunta(&mut self, id: &str);
    /// A resposta desse formulário, se chegou.
    fn resposta(&mut self) -> Option<Vec<u8>>;

    /// Um registro no anel do `cockpit`.
    fn escreve(&mut self, kind: u16, carga: &[u8]);

    /// Grava o episódio de um pedido na memória (ADR 0087, item 4). Sem
    /// memória, ou com o volume trancado, o pedido segue.
    fn registra(&mut self, episodio: &str, origem: Labels);
}

/// O que um erro dos serviços de IA diz ao usuário.
#[must_use]
pub fn motivo_da_ia(e: AiError) -> String {
    String::from(match e {
        AiError::ContextFull | AiError::Limit => "o pedido é longo demais para o modelo",
        AiError::Busy => "o modelo está ocupado",
        _ => "o modelo não está disponível",
    })
}
