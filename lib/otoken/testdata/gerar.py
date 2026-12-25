"""Gera os arquivos desta pasta com o llama.cpp (roda no host, uma vez).

    pip install llama-cpp-python==0.3.38 gguf==0.19.0
    python gerar.py granite-4.0-350m-Q4_K_M.gguf granite-4.2-3b-Q4_K_M.gguf

`vocab.txt` é um recorte do vocabulário do Granite com tudo o que o BPE pode
consultar nestes textos: os tokens comuns e os merges que são trecho de algum
caso, os 256 bytes e os tokens especiais. Por isso os ids saem iguais aos do
vocabulário inteiro.
"""

import pathlib
import sys

import gguf
import llama_cpp

# Casos de paridade: pt-BR, en-US, código e bordas.
CASES = [
 "Quanta memória está livre?",
 "Junte as notas de reunião desta semana num arquivo só.",
 "Leia esta página e me diga os prazos, por favor!",
 "Apague de vez a pasta antiga.",
 "A indústria de telhas de zinco entregou 1234567 peças em 24/12/2026 às 9h30.",
 "Ação, coração, pão-de-queijo, à vontade, pingüim, ÀÉÎÕÜÇ.",
 "O valor é R$ 1.234,56 (50% de desconto) — válido até amanhã…",
 "“Aspas curvas”, ‘simples’ e «angulares».",
 "What is the weather like today? I'm sure it's fine, we'll see.",
 "THEY'RE HERE AND I'VE BEEN WAITING; SHE'D SAY IT'S 'OK'.",
 "Don't stop: e-mail me at user@example.com or visit https://example.com/a?b=1&c=%20.",
 "fn main() {\n    let mut v: Vec<u32> = Vec::new();\n    for i in 0..10 {\n        v.push(i * 2);\n    }\n}\n",
 "def f(x):\n\treturn x**2  # comentário\n\n\nprint(f(3))",
 "{\"nome\": \"telha\", \"qtd\": 10.5, \"ok\": true}",
 "SELECT * FROM mara WHERE matnr = '000000000000012345'.",
 "DATA(lt_itens) = VALUE ty_t_item( FOR ls IN lt_base ( matnr = ls-matnr ) ).",
 "<p class=\"x\">Olá &amp; tchau</p> <!-- nota -->",
 "linha 1\r\nlinha 2\r\n\r\n",
 "   recuo inicial e espaços no fim   ",
 "a  b   c    d\te\t\tf\u00a0g\u2003h\u3000i",
 " \n \n  \n\t\n x",
 "",
 " ",
 "\n",
 "'",
 "''s 'S 'x 're 'RE 'll 'Ll",
 "١٢٣ ½ Ⅻ ² 𝟘 3.14159265",
 "日本語のテキスト、中文文本, 한국어, Ελληνικά, Привет мир, שלום, مرحبا",
 "emoji 😀👍🏽👨‍👩‍👧 e combinantes e\u0301 n\u0303 \ufeff zero\u200bwidth",
 "<|end_of_text|> <|start_of_role|>system<|end_of_role|> <|pad|>",
 "antidisestablishmentarianism pneumoultramicroscopicossilicovulcanoconiótico",
 "\u0000\u0001\u007f \U000e0001 \U0010ffff \u0378",
]


def byte_decoder():
    """Alfabeto de bytes do GPT-2, ao contrário."""
    printable = [*range(0x21, 0x7F), *range(0xA1, 0xAD), *range(0xAE, 0x100)]
    table = {chr(b): b for b in printable}
    for i, b in enumerate(sorted(set(range(256)) - set(printable))):
        table[chr(256 + i)] = b
    return lambda s: bytes(table[c] for c in s)


def main(small, large):
    here = pathlib.Path(__file__).parent
    fields = gguf.GGUFReader(small).fields
    tokens = fields["tokenizer.ggml.tokens"].contents()
    types = fields["tokenizer.ggml.token_type"].contents()
    merges = fields["tokenizer.ggml.merges"].contents()

    # O recorte sai do modelo pequeno e serve aos dois: no grande só mudam
    # os nomes de tokens especiais, que não são comuns (tipo 1).
    other = gguf.GGUFReader(large).fields
    assert other["tokenizer.ggml.token_type"].contents() == types
    assert other["tokenizer.ggml.merges"].contents() == merges
    others = other["tokenizer.ggml.tokens"].contents()
    assert all(kind != 1 or a == b for a, b, kind in zip(tokens, others, types))

    decode = byte_decoder()
    subs = set()
    for case in CASES:
        data = case.encode()
        for i in range(len(data)):
            for j in range(i + 1, min(len(data), i + 256) + 1):
                subs.add(data[i:j])
    with open(here / "vocab.txt", "w", encoding="utf-8", newline="\n") as f:
        f.write(f"N\t{len(tokens)}\n")
        for i, (token, kind) in enumerate(zip(tokens, types)):
            if kind != 1 or decode(token) in subs or len(decode(token)) == 1:
                f.write(f"T\t{i}\t{kind}\t{token}\n")
        for merge in merges:
            if b"".join(map(decode, merge.split(" "))) in subs:
                f.write(f"M\t{merge}\n")

    with open(here / "casos.txt", "w", newline="\n") as f:
        f.writelines(case.encode().hex() + "\n" for case in CASES)
    for pre, path in (("dbrx", small), ("granite-docling", large)):
        model = llama_cpp.Llama(model_path=path, vocab_only=True, verbose=False)
        with open(here / f"ids-{pre}.txt", "w", newline="\n") as f:
            for case in CASES:
                ids = model.tokenize(case.encode(), add_bos=False, special=False)
                f.write(" ".join(map(str, ids)) + "\n")


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
