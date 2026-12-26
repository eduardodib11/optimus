//! As specs de fábrica (T-876; ADR 0091, item 5): modelos que vêm na imagem,
//! preenchidos com o que o `statd` publica no `Feed@1` e conferidos pelo mesmo
//! validador das specs da IA. Só entra texto que o próprio `cockpit` escreve.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use ohud::{Cell, Rows, Spec};

use crate::estado::{Estado, Rede};

/// Amostras guardadas, uma por segundo: os pontos que um gráfico mostra.
pub const AMOSTRAS: usize = 120;

/// O processador e a memória, em por cento, das últimas [`AMOSTRAS`] leituras.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Historico {
    cpu: Vec<u8>,
    ram: Vec<u8>,
}

impl Historico {
    /// Guarda a leitura de agora e larga a mais antiga.
    pub fn amostra(&mut self, e: &Estado) {
        for (serie, v) in [(&mut self.cpu, e.cpu), (&mut self.ram, e.ram)] {
            if serie.len() == AMOSTRAS {
                serie.remove(0);
            }
            serie.push(v.min(100));
        }
    }
}

/// O que o `statd` diz além do [`Estado`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Saude {
    /// Drivers parados por falta de DMA.
    pub faltas_dma: u32,
    /// Serviços que reiniciaram.
    pub reiniciados: u32,
}

impl Saude {
    /// Da linha que o `statd` manda no `Feed`; coluna que falte conta zero.
    #[must_use]
    pub fn ler(tabela: &Rows) -> Self {
        let numero = |nome: &str| {
            let i = tabela.columns.iter().position(|c| c == nome)?;
            match tabela.rows.first()?.get(i)? {
                Cell::Number(n) if n.scale == 0 => u32::try_from(n.mantissa).ok(),
                _ => None,
            }
        };
        Self {
            faltas_dma: numero("faltas_dma").unwrap_or(0),
            reiniciados: numero("reiniciados").unwrap_or(0),
        }
    }
}

/// Um painel de fábrica.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Painel {
    /// Hora, rede e segurança.
    Sistema,
    /// O que pede atenção.
    Avisos,
    /// Processador e memória agora.
    Uso,
    /// Processador e memória nos últimos 2 minutos.
    Desempenho,
    /// Como está a rede.
    Rede,
}

impl Painel {
    /// Todos, na ordem dos lugares.
    pub const TODOS: [Self; 5] = [
        Self::Sistema,
        Self::Avisos,
        Self::Uso,
        Self::Desempenho,
        Self::Rede,
    ];

    const fn modelo(self) -> &'static str {
        match self {
            Self::Sistema => include_str!("../specs/sistema.json"),
            Self::Avisos => include_str!("../specs/avisos.json"),
            Self::Uso => include_str!("../specs/uso.json"),
            Self::Desempenho => include_str!("../specs/desempenho.json"),
            Self::Rede => include_str!("../specs/rede.json"),
        }
    }

    /// O modelo preenchido e validado. `None` só com um modelo errado, o que
    /// os testes recusam.
    #[must_use]
    pub fn spec(self, e: &Estado, saude: Saude, historico: &Historico) -> Option<Spec> {
        let mut json = String::from(self.modelo());
        let mut por = |chave: &str, valor: &str| {
            if json.contains(chave) {
                json = json.replace(chave, valor);
            }
        };
        let hora = e.minuto.map_or_else(
            || String::from("--:--"),
            |m| format!("{:02}:{:02}", m / 60, m % 60),
        );
        por("@hora@", &hora);
        por("@rede@", e.rede.texto());
        por(
            "@seguranca@",
            if e.dma_isolado {
                "Segurança em ordem"
            } else {
                "Segurança: atenção"
            },
        );
        por(
            "@nomes@",
            match e.rede {
                Rede::Desconectada => "Sem endereço",
                Rede::Segura => "Nomes consultados por DoT",
                Rede::SemDns => "Sem consulta de nomes",
                Rede::EmClaro => "Nomes consultados em claro",
            },
        );
        por("@cpu@", &format!("{}", e.cpu.min(100)));
        por("@ram@", &format!("{}", e.ram.min(100)));
        por("@cpu_fracao@", &fracao(e.cpu));
        por("@ram_fracao@", &fracao(e.ram));
        por("@cpu_pontos@", &pontos(&historico.cpu, e.cpu));
        por("@ram_pontos@", &pontos(&historico.ram, e.ram));
        por("@avisos@", &avisos(e, saude));
        ohud::validate(json.as_bytes()).ok()
    }
}

/// `41` como `0.41`.
fn fracao(por_cento: u8) -> String {
    let v = por_cento.min(100);
    format!("{}.{:02}", v / 100, v % 100)
}

/// O vetor JSON da série; antes da primeira amostra, só a leitura de agora.
fn pontos(serie: &[u8], agora: u8) -> String {
    let agora = [agora.min(100)];
    let serie = if serie.is_empty() { &agora } else { serie };
    let numeros: Vec<String> = serie.iter().map(|v| format!("{v}")).collect();
    format!("[{}]", numeros.join(","))
}

/// O vetor JSON dos avisos.
fn avisos(e: &Estado, s: Saude) -> String {
    let mut l = Vec::new();
    if !e.dma_isolado {
        l.push(String::from("Isolamento de DMA ausente"));
    }
    match e.rede {
        Rede::EmClaro => l.push(String::from("Nomes consultados em claro")),
        Rede::SemDns => l.push(String::from("Rede sem DNS")),
        Rede::Desconectada | Rede::Segura => {}
    }
    if s.faltas_dma > 0 {
        l.push(format!("Drivers parados por DMA: {}", s.faltas_dma));
    }
    if s.reiniciados > 0 {
        l.push(format!("Serviços reiniciados: {}", s.reiniciados));
    }
    if l.is_empty() {
        l.push(String::from("Nenhum aviso"));
    }
    format!("[\"{}\"]", l.join("\",\""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ohud::Body;

    fn estado(rede: Rede, dma_isolado: bool) -> Estado {
        Estado {
            cpus: 1,
            cpu: 100,
            ram: 7,
            rede,
            dma_isolado,
            minuto: Some(754),
        }
    }

    #[test]
    fn todos_os_modelos_passam_no_validador() {
        let pior = Saude {
            faltas_dma: u32::MAX,
            reiniciados: u32::MAX,
        };
        let mut h = Historico::default();
        for dados in [0, AMOSTRAS + 3] {
            for _ in 0..dados {
                h.amostra(&estado(Rede::Segura, true));
            }
            for rede in Rede::TODAS {
                for (dma, saude) in [(true, Saude::default()), (false, pior)] {
                    for p in Painel::TODOS {
                        let e = estado(rede, dma);
                        assert!(p.spec(&e, saude, &h).is_some(), "{p:?} {rede:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn historico_guarda_so_as_ultimas() {
        let mut h = Historico::default();
        for i in 0..=AMOSTRAS {
            h.amostra(&Estado {
                cpu: u8::from(i == 0),
                ..estado(Rede::Segura, true)
            });
        }
        assert_eq!((h.cpu.len(), h.ram.len()), (AMOSTRAS, AMOSTRAS));
        assert!(h.cpu.iter().all(|&v| v == 0), "a primeira saiu");
    }

    #[test]
    fn saude_vem_das_colunas_do_statd() {
        let linha = Rows {
            columns: ["cpu", "reiniciados", "faltas_dma"]
                .map(String::from)
                .to_vec(),
            rows: alloc::vec![
                [5, 1, 2]
                    .map(|v| Cell::Number(ohud::Number::int(v)))
                    .to_vec()
            ],
        };
        let s = Saude::ler(&linha);
        assert_eq!((s.faltas_dma, s.reiniciados), (2, 1));
        assert_eq!(
            Saude::ler(&Rows {
                rows: Vec::new(),
                ..linha
            }),
            Saude::default()
        );
    }

    #[test]
    fn avisos_dizem_o_que_o_statd_diz() {
        let saude = Saude {
            faltas_dma: 2,
            reiniciados: 1,
        };
        let e = estado(Rede::EmClaro, false);
        let h = Historico::default();
        let itens = |e: &Estado, s| match Painel::Avisos.spec(e, s, &h).unwrap().panels[0].body {
            Body::List { ref items, .. } => items.clone(),
            _ => unreachable!(),
        };
        assert_eq!(itens(&e, saude).len(), 4);
        let calmo = estado(Rede::Segura, true);
        assert_eq!(itens(&calmo, Saude::default()), ["Nenhum aviso"]);
    }
}
