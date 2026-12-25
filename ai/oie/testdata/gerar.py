"""Gera os vetores desta pasta com o llama.cpp (roda no host, uma vez).

    pip install llama-cpp-python==0.3.38
    python gerar.py target/modelos/sintetico.gguf granite-4.0-350m-Q4_K_M.gguf

Os dois arquivos saem de `cargo xtask modelos`. O formato está no `README.md`.
"""

import pathlib
import sys

import llama_cpp
import numpy as np

# Uma conversa curta com os marcadores do Granite 4.0.
PROMPT = (
    "<|start_of_role|>user<|end_of_role|>Quais são as três maiores cidades do "
    "Brasil? Responda em uma frase.<|end_of_text|>\n"
    "<|start_of_role|>assistant<|end_of_role|>"
)
GENERATED = 32
TOP = 8


def load(path, context):
    # Uma thread e sem `flash_attn`: a conta é a da definição do modelo.
    return llama_cpp.Llama(
        model_path=path,
        n_ctx=context,
        n_threads=1,
        n_threads_batch=1,
        logits_all=True,
        flash_attn=False,
        verbose=False,
    )


def logits(model, tokens):
    """Os logits de cada posição, um token por vez, como no `oie`."""
    model.reset()
    for token in tokens:
        model.eval([token])
    return np.array(model.scores[: len(tokens)], dtype=np.float32)


def number(x):
    return format(float(x), ".9g")


def synthetic(model, out):
    vocab = model.n_vocab()
    # Tokens ao acaso, sempre os mesmos, até perto do fim do contexto.
    tokens, state = [], 1
    for _ in range(500):
        state = (state * 1103515245 + 12345) % 2**31
        tokens.append((state >> 16) % vocab)
    scores = logits(model, tokens)
    out.write("T " + " ".join(map(str, tokens)) + "\n")
    for at in (0, 1, 60, 499):
        out.write(f"L {at} " + " ".join(map(number, scores[at])) + "\n")


def granite(model, out):
    tokens = model.tokenize(PROMPT.encode(), add_bos=False, special=True)
    prompt = len(tokens)
    scores = logits(model, tokens)
    while len(tokens) < prompt + GENERATED and tokens[-1] != model.token_eos():
        tokens.append(int(np.argmax(scores[-1])))
        model.eval(tokens[-1:])
        scores = np.array(model.scores[: len(tokens)], dtype=np.float32)
    print(model.detokenize(tokens[prompt:]).decode(errors="replace"))
    out.write("T " + " ".join(map(str, tokens)) + "\n")
    for at, row in enumerate(scores):
        top = np.argsort(-row, kind="stable")[:TOP]
        pairs = " ".join(f"{i}:{number(row[i])}" for i in top)
        out.write(f"M {at} {pairs}\n")


def main(small, real):
    here = pathlib.Path(__file__).parent
    with open(here / "sintetico.txt", "w", newline="\n") as out:
        synthetic(load(small, 512), out)
    with open(here / "granite-4.0-350m.txt", "w", newline="\n") as out:
        granite(load(real, 128), out)


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
