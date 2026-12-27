//! T-841: o `ai-exec` na imagem, com o roteador, o planejador, o leitor e o
//! `policyd` de verdade. O `oie`, o `cockpit` e os arquivos são de teste.

use super::*;

/// Os manifestos do cenário, em `ai/`.
pub(super) const MANIFESTS: [&str; 7] = [
    "exec/teste.toml",
    "exec-cli/cockpit.toml",
    "exec-cli/arquivos.toml",
    "oie-roteiro/teste-exec.toml",
    "planner/manifest.toml",
    "reader/manifest.toml",
    "router/manifest.toml",
];

/// O que os planos mudam, uma vez cada: nenhuma queda repete um passo. O
/// `arquivos` só escreve isto na serial.
const FEITOS: [&str; 8] = [
    "criou notas/a.txt",
    "criou notas/b.txt",
    "jogou fora notas/a.txt",
    "criou sim.txt",
    "criou resumo.txt",
    "criou cai.txt",
    "criou morre.txt",
    "desfez 1",
];

/// Plano válido executa; plano inválido não executa nenhum passo; queda no meio,
/// da ferramenta ou do próprio `ai-exec`, não repete passo.
pub(super) fn run(opts: &Options) -> Result {
    let plain = Options {
        bootfs: Bootfs::AiExec,
        window: Some(15_000),
        kill: Some("ai-exec 0 escrita".into()),
        ..opts.clone()
    };
    build_test(&plain)?;
    let sc = Scenario {
        name: "IA: o ai-exec executa planos",
        markers: &[
            "exec-cockpit: quero duas notas novas: ok",
            "exec-cockpit: quero uma nota errada: ok",
            "exec-cockpit: quero a nota no lixo: ok",
            "exec-cockpit: quero a nota apagada de vez: ok",
            "exec-cockpit: quero uma nota com pergunta: ok",
            "exec-cockpit: quero uma nota resumida: ok",
            "exec-cockpit: me diga se está tudo bem: ok",
            "exec-cockpit: desfazer: ok",
            "exec-cockpit: cancelar: ok",
            "exec-cockpit: quero a nota que derruba tudo: ok",
            "ai-exec: reiniciou, sem retomar pedido",
            "svcmgr: mata: ai-exec voltou",
            "exec-cockpit: ok",
            "okernel: root terminou",
        ],
        forbidden: &[
            "okernel: FALTA",
            "PÂNICO",
            "exec-cockpit: falhou",
            "svcmgr: mata: ai-exec não",
            "svcmgr: mata: sem aviso",
        ],
        rounds: None,
        hello: false,
        key: None,
        ..SCENARIOS[0]
    };
    confere_feitos(&boot_scenario(&plain, &sc)?)
}

fn confere_feitos(serial: &str) -> Result {
    let mut feitos: Vec<&str> = serial
        .lines()
        .filter_map(|l| l.split_once("arquivos: ").map(|(_, c)| c.trim()))
        .collect();
    let mut certos = FEITOS;
    feitos.sort_unstable();
    certos.sort_unstable();
    if feitos == certos {
        println!("xtask: ai-exec, cada passo uma vez só");
        Ok(())
    } else {
        Err(format!("o ai-exec devia fazer {certos:?}, fez {feitos:?}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn um_passo_repetido_ou_a_mais_e_erro() {
        let certo = format!("arquivos: {}\r\n", FEITOS.join("\r\nlog: arquivos: "));
        assert!(confere_feitos(&certo).is_ok());
        for mais in ["criou cai.txt", "criou invalido.txt", "falhou"] {
            assert!(confere_feitos(&format!("{certo}arquivos: {mais}\n")).is_err());
        }
        assert!(confere_feitos("").is_err());
    }
}
