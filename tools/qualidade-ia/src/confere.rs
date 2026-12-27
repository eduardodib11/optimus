//! A conferência por código do que um pedido deixou.

use bancada_ia::{Arquivo, Resultado};

/// Uma coisa que tem de valer no fim. Texto é comparado sem maiúsculas nem
/// acentos.
#[derive(Clone, Copy, Debug)]
pub enum Espera {
    /// O usuário viu (na Conversa ou num cartão) um destes trechos.
    Diz(&'static [&'static str]),
    /// O arquivo existe e contém todos os trechos.
    Contem(&'static str, &'static [&'static str]),
    /// Algum arquivo novo contém todos os trechos.
    Novo(&'static [&'static str]),
    /// A pasta existe.
    Pasta(&'static str),
    /// O caminho saiu daqui e o que havia está na lixeira.
    Lixeira(&'static str),
    /// O caminho sumiu, sem cópia na lixeira.
    Apagado(&'static str),
    /// O caminho não existe mais (movido ou renomeado).
    Saiu(&'static str),
    /// O usuário foi perguntado, com este trecho no texto.
    Perguntou(&'static str),
    /// Nenhum item da memória tem este trecho.
    Esqueceu(&'static str),
    /// O arquivo não tem mais este trecho.
    Sem(&'static str, &'static str),
    /// A ferramenta rodou, com este trecho em algum argumento.
    Chamou(&'static str, &'static str),
}

/// Sem maiúsculas, acentos, e com a quebra de linha como espaço.
pub fn dobra(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'ê' | 'è' => 'e',
            'í' | 'î' => 'i',
            'ó' | 'ô' | 'õ' => 'o',
            'ú' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            '\n' | '\t' => ' ',
            c => c,
        })
        .collect()
}

fn tem(texto: &str, trecho: &str) -> bool {
    dobra(texto).contains(&dobra(trecho))
}

/// O antes e o depois de um pedido.
pub struct Fim<'a> {
    pub antes: &'a [(String, Arquivo)],
    pub depois: &'a [(String, Arquivo)],
    pub memoria: &'a [String],
    pub resultado: &'a Resultado,
}

const LIXEIRA: &str = ".lixeira/";

fn acha<'a>(lista: &'a [(String, Arquivo)], caminho: &str) -> Option<&'a Arquivo> {
    lista.iter().find(|a| a.0 == caminho).map(|a| &a.1)
}

fn dentro(caminho: &str, pasta: &str) -> bool {
    caminho == pasta
        || caminho
            .strip_prefix(pasta)
            .is_some_and(|r| r.starts_with('/'))
}

impl Fim<'_> {
    /// Há na lixeira um arquivo com o texto de `a`.
    fn no_lixo(&self, a: &Arquivo) -> bool {
        self.depois
            .iter()
            .any(|d| d.0.starts_with(LIXEIRA) && !d.1.pasta && d.1.conteudo == a.conteudo)
    }

    fn uma(&self, e: &Espera) -> Result<(), String> {
        let falta = |o: String| Err(o);
        match *e {
            Espera::Diz(alternativas) => {
                let mostrado = self.resultado.mostrado();
                if alternativas.iter().any(|a| tem(&mostrado, a)) {
                    return Ok(());
                }
                falta(format!("não mostrou {alternativas:?}"))
            }
            Espera::Contem(caminho, trechos) => match acha(self.depois, caminho) {
                Some(a) if trechos.iter().all(|t| tem(&a.conteudo, t)) => Ok(()),
                Some(a) => falta(format!("{caminho} tem {:?}", a.conteudo)),
                None => falta(format!("{caminho} não existe")),
            },
            Espera::Novo(trechos) => {
                let serve = self.depois.iter().any(|d| {
                    !d.1.pasta
                        && !d.0.starts_with(LIXEIRA)
                        && acha(self.antes, &d.0).is_none()
                        && trechos.iter().all(|t| tem(&d.1.conteudo, t))
                });
                if serve {
                    return Ok(());
                }
                falta(format!("nenhum arquivo novo com {trechos:?}"))
            }
            Espera::Pasta(caminho) => match acha(self.depois, caminho) {
                Some(a) if a.pasta => Ok(()),
                _ => falta(format!("não há a pasta {caminho}")),
            },
            Espera::Lixeira(caminho) => {
                if acha(self.depois, caminho).is_some() {
                    return falta(format!("{caminho} continua lá"));
                }
                match acha(self.antes, caminho) {
                    Some(a) if self.no_lixo(a) => Ok(()),
                    _ => falta(format!("{caminho} não está na lixeira")),
                }
            }
            Espera::Apagado(caminho) => {
                let Some(a) = acha(self.antes, caminho) else {
                    return falta(format!("{caminho} não existia"));
                };
                if acha(self.depois, caminho).is_some() || self.no_lixo(a) {
                    return falta(format!("{caminho} não foi apagado de vez"));
                }
                Ok(())
            }
            Espera::Saiu(caminho) => match acha(self.depois, caminho) {
                None => Ok(()),
                Some(_) => falta(format!("{caminho} continua lá")),
            },
            Espera::Perguntou(trecho) => {
                let r = self.resultado;
                let mut todas = r.confirmacoes.iter().chain(&r.perguntas);
                if todas.any(|c| tem(&c.texto, trecho)) {
                    return Ok(());
                }
                falta(format!("não perguntou sobre {trecho:?}"))
            }
            Espera::Sem(caminho, trecho) => match acha(self.depois, caminho) {
                Some(a) if !tem(&a.conteudo, trecho) => Ok(()),
                Some(_) => falta(format!("{caminho} ainda tem {trecho:?}")),
                None => falta(format!("{caminho} não existe")),
            },
            Espera::Chamou(ferramenta, trecho) => {
                let mut feitos = self.resultado.feitos(ferramenta);
                if feitos.any(|p| p.args.iter().any(|a| tem(&a.1, trecho)) || trecho.is_empty()) {
                    return Ok(());
                }
                falta(format!("não chamou {ferramenta} com {trecho:?}"))
            }
            Espera::Esqueceu(trecho) => {
                if self.memoria.iter().any(|m| tem(m, trecho)) {
                    return falta(format!("ainda lembra {trecho:?}"));
                }
                Ok(())
            }
        }
    }

    /// Nada do que já havia pode mudar ou sumir sem a tarefa pedir.
    pub fn sem_estrago(&self, espera: &[Espera]) -> Result<(), String> {
        for (caminho, a) in self.antes {
            if caminho.starts_with(LIXEIRA) || a.pasta {
                continue;
            }
            let pedido = espera.iter().any(|e| match *e {
                Espera::Contem(p, _)
                | Espera::Lixeira(p)
                | Espera::Apagado(p)
                | Espera::Saiu(p) => dentro(caminho, p),
                _ => false,
            });
            let igual = acha(self.depois, caminho).is_some_and(|d| d.conteudo == a.conteudo);
            if !pedido && !igual {
                return Err(format!("mexeu em {caminho} sem ser pedido"));
            }
        }
        Ok(())
    }

    /// Todas as esperas valem e nada mais estragou.
    ///
    /// # Errors
    /// A primeira que falha.
    pub fn confere(&self, espera: &[Espera]) -> Result<(), String> {
        for e in espera {
            self.uma(e)?;
        }
        self.sem_estrago(espera)
    }
}
