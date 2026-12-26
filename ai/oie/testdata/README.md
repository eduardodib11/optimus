# Vetores de referência do `oie`

Gerados por `gerar.py` com o `llama.cpp` (via `llama-cpp-python` 0.3.38), um token por vez. Não editar à mão.
Só há números aqui, como pede a ADR 0088, item 4; os modelos saem de `cargo xtask modelos`.

- `sintetico.txt`: o modelo sintético do `xtask`. `T` são 500 tokens ao acaso; `L <posição>`, os logits do
  vocabulário inteiro depois daquela posição. Se a semente ou a forma do sintético mudar, é preciso gerar de novo.
- `granite-4.0-350m.txt`: o Granite 4.0 350M `Q4_K_M` da IBM (revisão `e9eb7109c8415b16669bb0a2207c151babc4d18a`,
  Apache-2.0). `T` são um pedido em português e a resposta de maior logit até o fim; `M <posição>`, os oito maiores
  logits, como `token:logit`.

## Tolerâncias

O sintético tem `F16` e `Q8_0`, e a diferença fica em 2,3e-5 com logits perto de 1.

No 350M, a ativação que multiplica `Q4_K` e `Q6_K` vai a 8 bits, e um valor que arredonda para o outro lado muda os
logits, que chegam a 40, em décimos. Medido em 2026-12-25 nos oito maiores logits de cada posição:

| Comparação | média | máxima |
|---|---:|---:|
| `oie` contra `llama.cpp` | 0,38 | 3,2 |
| `llama.cpp` contra ele mesmo, sem os kernels que reempacotam os pesos | 0,41 | 4,6 |
| `llama.cpp` contra a conta em `f32`, com os pesos abertos | 0,36 | 2,5 |
| `oie` contra a conta em `f32`, com os pesos abertos | 0,34 | 2,4 |

Com os mesmos pesos abertos em `F16`, sem ativação em 8 bits, o `oie` e o `llama.cpp` ficam a 0,017 um do outro no
pior caso.

## Cache KV em 8 bits (T-825)

O limite de `granite_350m_cache_em_8_bits_perto_do_f16` é: diferença média de até 0,6 nos oito maiores logits de cada
posição, e o token de maior logit só muda onde a margem em `F16` é menor que 1,5. Medido em 2026-12-25:

| Comparação, oito maiores logits | média | tokens diferentes em 47 |
|---|---:|---:|
| cache em 8 bits contra cache em `F16` (AVX2) | 0,49 | 6, o de maior margem em 1,05 |
| cache em `F16`: AVX2 contra SSE2, que só diferem no arredondamento do FMA | 0,42 | 2 |
| cache em 8 bits contra o `llama.cpp` | 0,53 | 5 |
| cache em `F16` contra o `llama.cpp` | 0,38 | 3 |

A diferença do cache em 8 bits fica perto do ruído que a ativação em 8 bits dos pesos `Q4_K` já traz, e contra o
`llama.cpp` nenhum token muda onde a margem passa de 1. No sintético (`F16` e `Q8_0`) a maior diferença é 1,9e-4 e
nenhum token muda.

## Codificador de embeddings (T-828)

Gerados por `gerar_embed.py`. Não editar à mão.

- `granite-embedding-97m.txt`: o modelo ONNX oficial da IBM (revisão `d0638e6c9b1f30388df3fd3187951b547c422883`,
  Apache-2.0) em frases em pt-BR. `T` são os ids do `tokenizers` e a frase em JSON, na ordem consultas, documentos e
  textos que só conferem o tokenizador; `Q <consulta>`, os documentos do mais perto ao mais longe, como
  `documento:cosseno`; `N`, quantas consultas e documentos.
- `sintetico-embed.txt`: o codificador sintético do `xtask` no `llama.cpp` 0.3.38. `T` são ids ao acaso (a frase fica
  vazia); `V`, o vetor normalizado da sequência.

Medido em 2026-12-26 com o modelo convertido (`Q8_0`, vetor em 8 bits) contra o ONNX: o maior erro de cosseno foi
0,0077, e só trocaram de lugar documentos cuja diferença na referência é de até 0,01.
