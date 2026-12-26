"""Gera os vetores de referência do codificador (roda no host, uma vez). O formato está no `README.md`.

`granite-embedding-97m.txt`, com o modelo ONNX oficial da IBM; os dois arquivos são os da revisão fixa em
`data/models/modelos.toml` (o ONNX fica em `onnx/model.onnx`):

    pip install onnxruntime==1.32.0 tokenizers==0.23.3 numpy
    python gerar_embed.py model.onnx tokenizer.json

`sintetico-embed.txt`, com o `llama.cpp`, sobre o GGUF que `comum::sintetico::gguf_embed(SEMENTE)` escreve:

    pip install llama-cpp-python==0.3.38 numpy
    python gerar_embed.py sintetico-embed.gguf
"""

import json
import pathlib
import random
import sys

import numpy as np

# Frases em pt-BR: cada consulta tem documentos sobre o mesmo assunto com outras palavras, e distratores.
CONSULTAS = [
    "aquele contrato do galpão",
    "quanto gastei com energia elétrica?",
    "como faço para reiniciar o roteador",
    "receita de bolo de cenoura",
    "data da próxima reunião com o fornecedor de aço",
    "meu exame de sangue do ano passado",
    "o caminhão que leva as telhas quebrou",
    "quero tirar férias em julho",
]
DOCUMENTOS = [
    "Locação do armazém industrial: aluguel mensal de R$ 12.500, vigência de 36 meses.",
    "Contrato de prestação de serviços de limpeza do escritório.",
    "Fatura de luz de novembro: R$ 843,20, consumo de 912 kWh.",
    "Boleto da internet vence todo dia 10.",
    "Se a rede cair, desligue o modem da tomada, espere trinta segundos e ligue de novo.",
    "Manual da impressora: como trocar o cartucho de tinta.",
    "Bata no liquidificador três cenouras, três ovos e uma xícara de óleo, depois junte a farinha e o açúcar.",
    "Lista de compras: arroz, feijão, café e sabão em pó.",
    "Visita da siderúrgica agendada para quinta-feira, 14h, na sala 2.",
    "Ata da assembleia de condomínio de março.",
    "Hemograma completo de 2025: glicose 92 mg/dL, colesterol total 181 mg/dL.",
    "Receita médica: tomar um comprimido a cada oito horas por sete dias.",
    "O veículo de entrega está parado na oficina com problema no motor.",
    "Orçamento de telhas galvanizadas trapezoidais de 0,43 mm, 250 metros.",
    "Pedido de descanso anual enviado ao RH para o período de 6 a 20 de julho.",
    "Holerite de agosto com horas extras e desconto do vale-transporte.",
]
# Para conferir o tokenizador: casos em que as regras de separação mudam.
TEXTOS = [
    "Olá, mundo! Ação, coração e CONSTITUIÇÃO.",
    "iPhone15ProMax e eBay; McDonald's vs. d'Água",
    "I'm sure YOU'RE right, they'LL see. l'ſ 'S 'Re",
    "3.14159 + 2,5 = 5,64159 (R$ 1.234.567,89)",
    "linha um\nlinha dois\r\n\r\n   recuo\t\ttab  \n",
    "https://exemplo.com.br/a/b?c=1&d=%20 !!!/\n//",
    "def soma(a: int, b: int) -> int:\n    return a+b  # só isso",
    "emoji 🚚💨 e acentos combinados: é ã Ç",
    "नमस्ते दुनिया — Привет — 你好，世界 — مرحبا",
    "   ",
    "a",
    "ǅǈ ʰ ª º ² ½ Ⅻ",
]


def sintetico(gguf):
    import llama_cpp

    m = llama_cpp.Llama(
        gguf,
        embedding=True,
        n_ctx=512,
        n_batch=512,
        n_ubatch=512,
        n_threads=1,
        pooling_type=llama_cpp.LLAMA_POOLING_TYPE_CLS,
        verbose=False,
    )
    fim = m.n_vocab()
    sorteio = random.Random(828)
    here = pathlib.Path(__file__).parent
    with open(here / "sintetico-embed.txt", "w", newline="\n") as out:
        # A janela local é de 8: as sequências longas passam dela várias vezes.
        for n in (3, 12, 30, 64):
            ids = [fim - 2] + [sorteio.randrange(256) for _ in range(n)] + [fim - 1]
            m._batch.reset()
            m._batch.add_sequence(ids, 0, True)
            m._ctx.kv_cache_clear()
            m._ctx.decode(m._batch)
            v = np.array(m._ctx.get_embeddings_seq(0)[: m.n_embd()], dtype=np.float64)
            out.write("T " + " ".join(map(str, ids)) + ' ""\n')
            out.write("V " + " ".join(f"{x:.6f}" for x in v / np.linalg.norm(v)) + "\n")


def main(onnx, tokenizer):
    import onnxruntime
    from tokenizers import Tokenizer

    tok = Tokenizer.from_file(tokenizer)
    sess = onnxruntime.InferenceSession(onnx, providers=["CPUExecutionProvider"])
    names = [i.name for i in sess.get_inputs()]

    def embed(text):
        ids = tok.encode(text).ids
        x = np.array([ids], dtype=np.int64)
        feeds = {"input_ids": x, "attention_mask": np.ones_like(x)}
        out = sess.run(None, {k: feeds[k] for k in names})[0]
        v = out[0, 0].astype(np.float64)  # CLS
        return ids, v / np.linalg.norm(v)

    frases = CONSULTAS + DOCUMENTOS
    vetores = []
    here = pathlib.Path(__file__).parent
    with open(here / "granite-embedding-97m.txt", "w", newline="\n", encoding="utf-8") as out:
        for text in frases + TEXTOS:
            ids, v = embed(text)
            vetores.append(v)
            out.write("T " + " ".join(map(str, ids)) + " " + json.dumps(text, ensure_ascii=False) + "\n")
        docs = np.array(vetores[len(CONSULTAS) : len(frases)])
        for q in range(len(CONSULTAS)):
            sim = docs @ vetores[q]
            ordem = np.argsort(-sim, kind="stable")
            out.write(f"Q {q} " + " ".join(f"{d}:{sim[d]:.6f}" for d in ordem) + "\n")
        out.write(f"N {len(CONSULTAS)} {len(DOCUMENTOS)}\n")
    maior = max(np.abs(v).max() for v in vetores)
    print("maior componente", maior, "p99.9", np.quantile(np.abs(vetores), 0.999))


if __name__ == "__main__":
    if len(sys.argv) == 2:
        sintetico(sys.argv[1])
    else:
        main(sys.argv[1], sys.argv[2])
