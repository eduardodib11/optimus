# OPL v1

A linguagem das regras do `policyd` (SDD v1.0, seção 12.6; ADR 0086, itens 4 a 6). O compilador e o avaliador são a crate `ai/opl`; o que está aqui e o que ela aceita são a mesma coisa, e os exemplos de `ai/opl/testdata/` são testes e sementes do fuzz.

**Uma regra só endurece.** Não existe `permit`. A decisão de uma política é a mais severa entre as regras que valem, e o `policyd` fica com a mais severa entre ela e a classe de base da ferramenta (ADR 0086, item 4). Juntar políticas (as de fábrica e as do usuário) só pode endurecer, em qualquer ordem.

Decisões, da mais branda à mais severa: nenhuma regra, `confirm(level: screen)`, `confirm(level: physical)`, `deny`.

## Exemplo

```
// Comentário até o fim da linha.
rule "e-mail para fora exige confirmação" {
  when tool == "mail.send" and recipient.domain not in user.trusted_domains
  then confirm(level: physical, show: [recipient, subject, provenance])
}
rule "dado externo não escolhe destinatário" {
  when tool.risk >= R3 and arg("recipient").taint == EXTERNAL
  then confirm(level: physical, warn: "destinatário veio de conteúdo externo")
}
```

## Gramática

```
politica  = { regra } ;
regra     = "rule" texto "{" "when" condicao "then" efeito "}" ;
efeito    = "deny" | "confirm" [ "(" [ param { "," param } ] ")" ] ;
param     = "level" ":" ( "screen" | "physical" )
          | "show" ":" "[" nome { "," nome } "]"
          | "warn" ":" texto ;

condicao  = conjuncao { "or" conjuncao } ;
conjuncao = unario { "and" unario } ;
unario    = "not" unario | "(" condicao ")" | atomo ;

atomo     = "tool" ( "==" | "!=" ) texto
          | "tool" [ "not" ] "in" conjunto
          | "tool" "." "risk" comp risco
          | "rate" "(" janela ")" comp inteiro
          | etiqueta [ "not" ] "in" origem
          | origem ( "==" | "!=" ) etiqueta
          | valor ( "==" | "!=" ) literal
          | valor ( "<" | "<=" | ">" | ">=" ) numero
          | valor [ "not" ] "in" conjunto ;

origem    = "taint" | argumento "." "taint" ;
valor     = argumento [ "." "domain" ] ;
argumento = nome | "arg" "(" texto ")" ;
conjunto  = "user" "." nome | "[" texto { "," texto } "]" ;
literal   = texto | numero | "true" | "false" ;
comp      = "==" | "!=" | "<" | "<=" | ">" | ">=" ;
risco     = "R0" | "R1" | "R2" | "R3" | "R4" ;
etiqueta  = "USER" | "SYSTEM" | "LOCAL" | "EXTERNAL" | "AI" ;
janela    = "minute" | "hour" | "day" ;
```

- `nome`: `[a-z_][a-z0-9_]*`, até 64 bytes. As palavras `rule when then and or not in tool arg taint rate true false` só valem como argumento na forma `arg("…")`.
- `texto`: entre aspas, UTF-8, até 200 bytes, com os escapes `\"` e `\\`. Sem caractere de controle, separador de linha ou controle de direção, como no HUD Spec, porque nome e aviso aparecem na Faixa.
- `numero`: decimal exato, `-?[0-9]+(.[0-9]+)?`, até 18 dígitos. `inteiro` é um número sem casas e não negativo, até 4294967295.

## Significado

- **Argumentos** são os do contrato da ferramenta, com o valor que o `policyd` recebeu.
- **Origem** é um conjunto. `x.taint == EXTERNAL` e `EXTERNAL in x.taint` querem dizer "contém `EXTERNAL`"; `!=` e `not in`, "não contém". A origem de um argumento inclui a do contexto (fluxo implícito, ADR 0085, item 5). `taint` sozinho é a união do contexto e de todos os argumentos.
- **`.domain`** é o domínio de um e-mail (`a@x.com`) ou de uma URL `http`/`https`, sem a porta e sem o ponto final, comparado sem diferenciar maiúsculas. A comparação é exata: `x.com` não inclui `a.x.com`. O resto (nome com endereço, lista de endereços, usuário na URL, `\`, `%`, não ASCII) é ilegível.
- **`user.nome`** é uma lista guardada pelo `policyd`. Uma lista que ainda não existe é vazia.
- **`rate(janela)`** é o número de pedidos anteriores desta ferramenta nos últimos 60 s, 3600 s ou 86400 s.

### Três estados e falha fechada

Um átomo é verdadeiro, falso ou **talvez**. É talvez quando não dá para conferir: domínio ilegível, tipo que não combina (texto comparado com número, lista ou registro), lista ou contador indisponível. `not talvez` é talvez; `and` é o mais fraco dos dois lados e `or` o mais forte, na ordem falso, talvez, verdadeiro. **A regra vale quando a condição não é falsa.**

Um argumento que a ferramenta não tem não é talvez: o átomo sobre ele é **falso**, e portanto `!=`, `not in` e `not` sobre ele são verdadeiros. Para uma regra valer só em uma ferramenta, comece por `tool == "…"`. A OPL não conhece o catálogo: um nome de argumento errado faz a regra nunca casar (ou sempre, se negado), e conferir os nomes cabe a quem carrega a regra.

## Arquivos do usuário

Em `/data/policy` (ADR 0099), lidos a cada pedido, cada um com até 16 KiB:

- `regras.opl`: uma política nesta linguagem;
- `listas`: uma linha `nome item` para cada item de `user.nome`. Linha vazia ou começada por `//` é ignorada.

O `policyd` só acrescenta no fim, e só com o sim do usuário na Faixa (ADR 0105): o domínio de uma `web.fetch` aceita vira uma linha `known_domains`, e a regra proposta por `Policy@1.propose` entra em `regras.opl`. A proposta é uma regra só, `confirm`, numa linha, sem comentário e sem `«»`, e o texto inteiro tem de caber na Faixa. Com uma URL que leva dado `LOCAL` o domínio não é guardado.

Sem o arquivo, não há regras nem itens. Se `regras.opl` existe e não carrega, todo passo R2 e R3 é negado. Se `listas` não carrega ou tem uma linha fora do formato, toda consulta a uma lista é "talvez".

## Confirmação

Quando várias regras valem, o `policyd` fica com o maior nível e mostra os avisos e os itens de `show` de todas. Sem `level`, `confirm` é `physical`. `show` pede nomes de argumentos e `provenance` no resumo; o texto do resumo continua sendo o do `policyd` (ADR 0086, item 1).

## Limites

| O quê | Máximo |
|---|---|
| Texto da política | 16 KiB |
| Binário | 64 KiB |
| Regras, com nomes únicos | 128 |
| `not` e parênteses aninhados | 16 |
| Itens de `show` ou de lista literal | 32 |

Qualquer violação recusa o texto inteiro e diz a linha em que o compilador parou.

## Formato binário

`compile` gera `"OPL"`, o byte de versão `1`, o número de regras (`u8`) e, por regra: nome, decisão (1 tela, 2 física, 3 negado), aviso, itens de `show`, o tamanho do código (`u16`) e o código da condição em forma pós-fixada. Textos são `u8` de tamanho e UTF-8; inteiros em little-endian. `Policy::load` confere o binário inteiro antes de qualquer decisão, e a avaliação não aloca nem recorre. Mudar o formato muda o byte de versão.
