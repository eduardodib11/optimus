# Referência de paridade do `otoken`

Gerados por `gerar.py` com o `llama.cpp` (via `llama-cpp-python` 0.3.38). Não editar à mão.

- `casos.txt`: um texto por linha, em hexadecimal.
- `ids-dbrx.txt`: os ids do Granite 4.0 350M (o 1B usa o mesmo vocabulário).
- `ids-granite-docling.txt`: os ids do Granite 4.2 3B.
- `vocab.txt`: recorte do `tokenizer.ggml.*` do Granite, só com o que estes textos consultam.

Origem: `ibm-granite/granite-4.0-350m-GGUF` (revisão `e9eb7109c8415b16669bb0a2207c151babc4d18a`) e
`ibm-granite/granite-4.2-3b-GGUF` (revisão `c40945d71cd90f249a56985e8155551a9188dc30`), da IBM,
sob Apache-2.0. Nenhum peso de modelo está aqui.

A ADR 0088 (item 4) diz que só os números da referência entram no repositório. O recorte do
vocabulário é uma exceção: sem ele a CI não teria como comparar os ids.
