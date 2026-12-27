//! Os blocos dos tokens de `spec.json` (T-746), escritos sem alocar: o heap
//! custaria ao `hudcli` mais cota do que a imagem de teste tem. O `xtask`
//! inclui este arquivo para saber o quadro que o `cockpit` tem de mostrar.

use ohud::Number;
use ohud::token::Writer;

/// Lado da imagem do token `logo`.
pub const LADO: u16 = 48;
/// Bytes do maior bloco (a imagem e o cabeçalho).
pub const MAX: usize = 16 + 48 * 48 * 4;
/// A sugestão que o `hudcli` manda, no papel da IA (T-877).
pub const SUGESTAO: &str = "liste meus arquivos modificados hoje";
/// Os tokens `instantaneo`.
pub const INSTANTANEOS: [&str; 3] = ["leituras", "discos", "logo"];

/// Escreve o bloco do token `nome` em `buf` e devolve o tamanho; `uso` é o
/// que o `fluxo` `mem` diz: a memória em uso, em por cento.
pub fn bloco(nome: &str, uso: u8, buf: &mut [u8]) -> Option<usize> {
    let w = match nome {
        // A série do gráfico.
        "leituras" => {
            let mut w = Writer::table(buf, 1, 5);
            w.name("Leituras");
            for v in [3, 8, 5, 13, 9] {
                w.number(Number::int(v));
            }
            w
        }
        "discos" => {
            let mut w = Writer::table(buf, 2, 2);
            w.name("partição");
            w.name("MiB");
            for (parte, mib) in [("sistema", 512), ("dados", 2048)] {
                w.text(parte);
                w.number(Number::int(mib));
            }
            w
        }
        // Um degradê.
        "logo" => {
            let mut w = Writer::image(buf, LADO, LADO);
            for y in 0..u32::from(LADO) {
                for x in 0..u32::from(LADO) {
                    w.pixel(0xff00_0000 | (x * 5) << 16 | (y * 5) << 8 | 0xa0);
                }
            }
            w
        }
        "mem" => {
            let mut w = Writer::table(buf, 1, 1);
            w.name("uso");
            w.number(Number::int(i64::from(uso)));
            w
        }
        _ => return None,
    };
    w.finish()
}
