# Gramática do `oie`

Formato do texto entregue a `optimus.ai.Infer@1.gramatica` (ADR 0084, item 11;
T-826). O leitor é `lib/ogbnf`. É um subconjunto do GBNF do `llama.cpp`.

## Texto

UTF-8, até 64 KiB, uma regra por linha. A regra inicial é `root`.

```
# comentário até o fim da linha
root  ::= "sim" | "não" (", " nome){0,3}
nome  ::= [a-zà-ÿ]+
```

A regra termina na quebra de linha, salvo dentro de parênteses ou logo depois
de `::=` e de `|`.

| Construção | Significado |
|---|---|
| `nome` | letras ASCII, dígitos, `-` e `_` |
| `"..."` | os caracteres, em ordem |
| `[...]`, `[^...]` | um caractere das faixas, ou fora delas; `-` no fim é literal |
| `.` | um caractere qualquer |
| `( ... )` | grupo |
| `a \| b` | um ou outro |
| `x*`, `x+`, `x?` | 0 ou mais, 1 ou mais, 0 ou 1 |
| `x{m}`, `x{m,}`, `x{m,n}` | contagem exata, mínima, ou de `m` a `n` |

Escapes em literais e classes: `\\`, `\"`, `\[`, `\]`, `\n`, `\r`, `\t`,
`\xHH`, `\uHHHH` e `\UHHHHHHHH`. Os três últimos são code points, não bytes.
Classes e `.` contam caracteres Unicode, e o que a gramática produz é sempre
UTF-8 válido, mesmo quando um token parte um caractere.

Não há referência a token (`<...>`) nem negação (`!`). O texto nunca produz
token de controle.

## Recusas (`BadGrammar`)

- construção fora da tabela acima;
- falta de `root`, regra usada sem definição ou definida duas vezes;
- recursão à esquerda, direta ou por outra regra;
- regra que nunca termina;
- classe que não aceita caractere nenhum;
- contagem acima de 65535, mais de 32 parênteses ou repetições uns dentro dos
  outros, ou autômato com mais de 100 000 estados.

## Geração

A cada passo só valem os tokens que continuam uma frase de `root`; o token de
fim do modelo vale quando o texto já é uma frase inteira.

| Situação | Motivo no `FIM` |
|---|---|
| o modelo escolhe o fim, ou nada mais cabe na frase | `Fim` |
| o limite acaba com a frase fechada | `Limite` |
| o limite acaba com a frase aberta | `Incompleto` |

Uma gramática aceita pode ainda passar dos tetos de tempo ou memória durante a
geração (muitas alternativas sem consumir texto, ou aninhamento sem fim). A
geração então termina com `Falha`.
