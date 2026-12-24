# ADR 0092: GGUF aceita `Q6_K` e `F32` de uma dimensão

- Status: aceita (aprovada pelo Eduardo em 2026-12-24)
- Data: 2026-12-24
- Origem: T-821 (`lib/ogguf`), achado junto com a T-820
- Relaciona-se com: ADR 0084 (ajusta o item 4), 0088 (modelos)

## Contexto

A ADR 0084, item 4, aceita só os tipos `Q4_K`, `Q5_K`, `Q8_0`, `F16` e `BF16`. Os cabeçalhos dos três modelos da ADR 0088 (arquivos `Q4_K_M` oficiais da IBM) foram lidos em 2026-12-24 e nenhum cabe nessa lista:

| Modelo (revisão) | `Q4_K` | `Q6_K` | `F32` (1 dimensão) |
|---|---:|---:|---:|
| Granite 4.0 350M (`e9eb710`) | 168 | 29 | 57 |
| Granite 4.0 1B (`638f3dd`) | 240 | 41 | 81 |
| Granite 4.2 3B (`c40945d`) | 241 | 41 | 81 |

`Q4_K_M` é uma mistura: metade das camadas usa `Q6_K` em `attn_v` e `ffn_down`, e a matriz de saída (`token_embd` amarrada, ou `output` no 3B) também vai em `Q6_K`. Os `F32` são só os vetores das normalizações RMSNorm, que o `llama.cpp` não quantiza.

## Decisão

No item 4 da ADR 0084, a lista de tipos passa a ser:

- tensores de duas ou mais dimensões: `Q4_K`, `Q5_K`, `Q6_K`, `Q8_0`, `F16` e `BF16`;
- tensores de uma dimensão: os mesmos e `F32`.

O resto da ADR 0084 não muda. A T-823 ganha um kernel de produto escalar para `Q6_K` (escalar, SSE2 e AVX2), e a T-824 lê as normalizações em `F32`.

## Alternativas consideradas

- **Converter os modelos no empacotamento** para só `Q4_K` e `F16`: o arquivo deixa de ser o que o autor publicou, o `cargo xtask modelos` precisaria requantizar (e de um quantizador nosso ou do `llama.cpp`), e tirar o `Q6_K` da matriz de saída piora a qualidade. Rejeitada.
- **Trocar para arquivos `Q8_0`:** não precisa de `Q6_K`, mas ainda tem `F32` e quase dobra o tamanho, o que estoura o teto do perfil Lite. Rejeitada.

## Consequências

- Um kernel a mais para escrever e testar na T-823.
- O leitor recusa `F32` em matrizes, então um modelo inteiro em `F32` continua recusado.
