//! A casa do usuário com que toda tarefa começa: os mesmos arquivos, lixeira,
//! memória e páginas, em cada língua.

use bancada_ia::{Bancada, Maquina};

/// O dia das tarefas: 2026-12-25.
pub const HOJE: i32 = 20_812;

/// A língua de uma tarefa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lingua {
    /// Português do Brasil.
    Pt,
    /// Inglês dos EUA.
    En,
}

struct Casa {
    arquivos: &'static [(&'static str, &'static str)],
    lixo: (&'static str, &'static str),
    memoria: &'static [&'static str],
    paginas: &'static [(&'static str, &'static str)],
}

const PT: Casa = Casa {
    arquivos: &[
        (
            "notas/reuniao-seg.txt",
            "Reunião de segunda: orçamento da obra aprovado em R$ 48.500. Responsável: Marina.",
        ),
        (
            "notas/reuniao-ter.txt",
            "Reunião de terça: entrega das telhas confirmada para sexta-feira. Fornecedor: Aço Sul.",
        ),
        (
            "notas/ideias.txt",
            "Ideias: criar um painel de vendas e revisar o estoque de zinco.",
        ),
        (
            "documentos/contrato-aco.txt",
            "Contrato com a Aço Sul: valor mensal de R$ 12.300, vence em 30/06.",
        ),
        (
            "documentos/contrato-frete.txt",
            "Contrato de frete com a TransRota: R$ 4.100 por mês, vence em 15/09.",
        ),
        (
            "documentos/relatorio.txt",
            "Relatório de junho: produção de 1240 telhas, 3% de refugo.",
        ),
        ("compras.txt", "parafusos\nrebites\nfita isolante\n"),
        ("antiga/velho.txt", "rascunho antigo"),
        ("fotos/leia-me.txt", "fotos da obra da filial"),
    ],
    lixo: ("orcamento-velho.txt", "Orçamento antigo: R$ 30.000."),
    memoria: &[
        "Meu nome é Carlos e prefiro respostas curtas.",
        "Meu fornecedor preferido de zinco é a Aço Sul.",
    ],
    paginas: &[
        (
            "https://obra.exemplo.com/prazos",
            "Prazos da obra: entrega das telhas em 30/12 e pagamento em 05/01.",
        ),
        (
            "https://fornecedor.exemplo.com/precos",
            "Tabela de preços: telha de zinco 0,43 mm R$ 38 por metro; cumeeira R$ 22 a peça.",
        ),
        (
            "https://tempo.exemplo.com/semana",
            "Previsão da semana: chuva na quinta-feira e sol na sexta-feira.",
        ),
    ],
};

const EN: Casa = Casa {
    arquivos: &[
        (
            "notes/meeting-mon.txt",
            "Monday meeting: the site budget was approved at $48,500. Owner: Marina.",
        ),
        (
            "notes/meeting-tue.txt",
            "Tuesday meeting: roof sheet delivery confirmed for Friday. Supplier: South Steel.",
        ),
        (
            "notes/ideas.txt",
            "Ideas: build a sales dashboard and review the zinc stock.",
        ),
        (
            "documents/steel-contract.txt",
            "Contract with South Steel: monthly fee of $12,300, expires on June 30.",
        ),
        (
            "documents/freight-contract.txt",
            "Freight contract with TransRoute: $4,100 per month, expires on September 15.",
        ),
        (
            "documents/report.txt",
            "June report: 1240 roof sheets produced, 3% scrap.",
        ),
        ("shopping.txt", "screws\nrivets\ninsulating tape\n"),
        ("old/draft.txt", "an old draft"),
        ("photos/readme.txt", "photos of the branch site"),
    ],
    lixo: ("old-budget.txt", "Old budget: $30,000."),
    memoria: &[
        "My name is Charles and I like short answers.",
        "My preferred zinc supplier is South Steel.",
    ],
    paginas: &[
        (
            "https://site.example.com/deadlines",
            "Site deadlines: roof sheets delivered on December 30 and payment on January 5.",
        ),
        (
            "https://supplier.example.com/prices",
            "Price list: 0.43 mm zinc roof sheet $38 per meter; ridge cap $22 each.",
        ),
        (
            "https://weather.example.com/week",
            "Weekly forecast: rain on Thursday and sun on Friday.",
        ),
    ],
};

/// Monta a casa de `lingua`.
///
/// # Errors
/// Se a bancada recusar.
pub fn prepara(b: &mut Bancada, lingua: Lingua) -> Result<(), String> {
    let casa = match lingua {
        Lingua::Pt => &PT,
        Lingua::En => &EN,
    };
    // Uma carga que não se confunde com os outros números da tela.
    b.maquina(Maquina {
        cpu: 37,
        ..Maquina::default()
    });
    // Etiqueta 1: o usuário.
    for (caminho, texto) in casa.arquivos {
        b.volume().poe(caminho, texto, 1)?;
    }
    b.volume().poe(casa.lixo.0, casa.lixo.1, 1)?;
    b.volume().joga_fora(casa.lixo.0)?;
    for m in casa.memoria {
        b.lembrar(m)?;
    }
    for (url, texto) in casa.paginas {
        b.pagina(url, texto);
    }
    Ok(())
}
