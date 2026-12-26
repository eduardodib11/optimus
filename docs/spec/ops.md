# OPS v1 (Optimus Plan Script)

A linguagem em que o `ai-planner` diz ao `ai-exec` o que fazer (SDD v1.0, 12.2 a 12.5; ADR 0020 e ADR 0085). O leitor, a checagem de tipos e o interpretador são a crate `ai/ops`. Os blocos `ops` e `ops-erro` deste arquivo são testes: os primeiros têm de ser aceitos e os segundos recusados com o erro indicado.

O plano é entrada hostil: o modelo que o escreveu pode ter sido manipulado por injeção de prompt. Por isso o plano é conferido **por inteiro** antes do primeiro passo e é recusado na primeira violação. A mensagem do erro, com linha e coluna, volta ao planejador e gasta um replanejamento.

## Exemplo

É o exemplo do SDD 12.4 (nos testes, `mail.list` e `reader.summarize` são ferramentas de um catálogo de exemplo; o M8 não tem e-mail).

```ops
plan "resumir e-mails de hoje" {
     let msgs = mail.list(folder: "inbox", since: today())
     let resumo = reader.summarize(msgs, schema: Resumo)                // EXTERNAL
     ui.show(panel: "lista", data: resumo)
     if resumo.urgentes.len() > 0 {
         ask_user("Quer responder aos urgentes agora?")
     }
}
```

## Gramática

```text
plano     = "plan" texto bloco
bloco     = "{" { instrucao } "}"
instrucao = "let" nome "=" expr
          | "if" expr bloco { "else" "if" expr bloco } [ "else" bloco ]
          | "for" nome "in" expr bloco
          | chamada
expr      = e { "or" e }
e         = nao { "and" nao }
nao       = "not" nao | comparacao
comparacao= posfixo [ ( "==" | "!=" | "<" | "<=" | ">" | ">=" ) posfixo ]
posfixo   = primario { "." nome | "." "len" "(" ")" | "[" expr "]" }
primario  = numero | "-" numero | texto | "true" | "false" | nome
          | chamada | "[" [ expr { "," expr } ] "]" | "(" expr ")"
chamada   = [ nome "." ] nome "(" [ arg { "," arg } ] ")"
arg       = [ nome ":" ] expr
```

- **Nome:** `[A-Za-z_][A-Za-z0-9_]{0,31}`, fora as palavras `plan let if else for in and or not true false`.
- **Texto:** entre aspas, numa linha só, com os escapes `\"`, `\\`, `\n` e `\t`.
- **Número:** decimal exato, o mesmo da HUD Spec (`12`, `-3.50`): até 18 dígitos, sem expoente e sem ponto flutuante.
- **Comentário:** `//` até o fim da linha.
- **Caracteres:** o plano é UTF-8 e não tem caractere de controle (fora `\n`, `\t` e o `\r` de um `\r\n`), separador de linha (U+2028, U+2029), marca de direção (U+061C, U+200E, U+200F, U+202A a U+202E, U+2066 a U+2069) nem U+FEFF, nem dentro de comentário: esses caracteres forjam o que aparece na tela.

## Limites

| Limite | Valor |
|---|---|
| Tamanho do plano | 16 KiB |
| Instruções (cada `else if` conta uma) | 64 |
| Blocos `if`/`for` aninhados | 4 |
| Altura de uma expressão (parênteses e `not` aninhados também contam) | 8 |
| Itens de uma lista | 256 |
| Passos executados | 512 |

Os cinco primeiros são conferidos antes de rodar. O tamanho das listas que as ferramentas devolvem e o número de passos dependem dos dados, então o interpretador os confere durante a execução e para o plano no limite. Ele também para um plano que gasta trabalho demais entre os passos (2²⁰ instruções, voltas de laço e nós de expressão): quatro laços vazios sobre listas cheias dariam 4 bilhões de voltas sem dar um passo.

## Tipos

`texto`, `numero`, `logico`, `data`, `lista<T>` e `registro`. Não há conversão implícita. `data` é um dia, sem hora.

- Uma lista escrita no plano tem pelo menos um item, todos do mesmo tipo simples (`texto`, `numero`, `logico` ou `data`).
- `==` e `!=` comparam dois valores simples do mesmo tipo. `<`, `<=`, `>` e `>=` comparam dois `numero` ou duas `data`.
- `and`, `or` e `not` pedem `logico`; a condição de um `if` também. `and` para no primeiro `false` e `or` no primeiro `true`: `l.len() > 0 and l[0] == "a"` não falha com a lista vazia.
- `x.len()` vale para `lista` e `texto` (em caracteres). `lista[i]` pede um `numero` inteiro a partir de 0; fora da lista, o plano para ali.
- `registro.campo` só com campo que o registro tem.
- Não há aritmética nem junção de textos: conta se faz com a ferramenta `calc.eval`.

## Nomes

`let` e `for` criam um nome que vale até o fim do bloco. Não há reatribuição nem sombra: declarar um nome já visível é erro. Os nomes dos esquemas do leitor são reservados.

## Chamadas

**Uma instrução dá no máximo um passo.** Uma chamada com efeito (ferramenta, `reader.extract`, `ask_user`, `ui.show`) só aparece sozinha numa instrução ou logo depois de `let nome =`; nunca dentro de uma expressão. `today()` e `date("AAAA-MM-DD")` são puras e valem em qualquer lugar.

Os argumentos posicionais vêm antes dos nomeados, e cada parâmetro é dado exatamente uma vez.

| Chamada | Devolve |
|---|---|
| `today()` | `data` de hoje |
| `date("AAAA-MM-DD")` | essa `data`; o texto é escrito no plano e a data tem de existir |
| `ask_user(question)` | `logico`: a resposta de sim ou não do usuário |
| `ui.show(panel: texto, data: qualquer)` | nada |
| `reader.extract(source, schema: Esquema)` | o registro do esquema; com `Resposta`, leva também `question: texto` |
| ferramenta do catálogo | o tipo do catálogo, gerado pelo `oidlc` (ADR 0085, itens 9 a 11) |

### Esquemas do leitor

| Esquema | Campos |
|---|---|
| `Resumo` | `texto: texto`, `pontos: lista<texto>`, `urgentes: lista<texto>` |
| `Fatos` | `fatos: lista<texto>` |
| `Contatos` | `pessoas: lista<Pessoa>`; `Pessoa` tem `nome`, `email`, `telefone` (textos) |
| `Compromissos` | `itens: lista<Compromisso>`; `Compromisso` tem `data: data` e `descricao: texto` |
| `Tabela` | `colunas: lista<texto>`, `linhas: lista<lista<texto>>` |
| `Resposta` | `resposta: texto`, `encontrada: logico` |

## Ferramentas do sistema

A ponte entre os tipos do OIDL e os do plano é `ai/exec/src/ponte.rs` (T-841):

- Inteiro vira `numero`; `string` e nome de enumeração, `texto`; `vec`, `lista`; `struct`, `registro`. Um inteiro acima de 2⁶³ é erro da ferramenta.
- `Timestamp` vira dois campos: `x`, a `data` em UTC, e `x_time`, um `texto` como `14:05 UTC`.
- O plano não vê `auth` nem as etiquetas a gravar, que o `ai-exec` preenche, nem a paginação (`cursor`, `offset`, `next`): o `ai-exec` percorre as páginas até 256 itens ou 256 KiB de texto.
- O campo `origin` de um retorno não aparece: vira a etiqueta do registro. Zero ou um valor desconhecido é `EXTERNAL`.

Antes do primeiro passo, o `ai-exec` recusa também o que só o catálogo sabe: texto maior que o do contrato, nome de enumeração que não existe, número fora da faixa e `today()` sem relógio.

## Origem

Cada valor leva um conjunto de etiquetas (`USER`, `SYSTEM`, `LOCAL`, `EXTERNAL`, `AI`), e cada passo sai com as de cada argumento e as do **contexto**, que é a origem do que decidiu que ele acontece (ADR 0085, itens 4 a 6). Não há sintaxe para isso: o plano não escolhe nem apaga etiqueta.

| De onde vem o valor | Etiquetas |
|---|---|
| Escrito no plano (texto, número, data, lista) | `AI` e as de tudo o que o planejador leu; se quem executa não disser o que ele leu, `EXTERNAL` |
| `today()` | `SYSTEM` |
| Comparação, `not`, `len()` | a união dos operandos |
| `and`, `or` | a união dos operandos avaliados |
| `registro.campo` | as do campo e as próprias do registro |
| `lista[i]` | as da lista inteira e as do índice: um item externo a mais muda quem está em cada posição |
| Item de um `for` | as do item e as próprias da lista |
| Retorno de uma ferramenta | as que o catálogo declara, as de todos os argumentos e as do contexto |
| `ask_user` | `USER`, as da pergunta e as do contexto: um "sim" a uma pergunta escrita por um e-mail é `EXTERNAL` |
| `reader.extract` | `AI`, as da fonte, as da pergunta e as do contexto |

Um retorno `stored` traz as etiquetas gravadas no arquivo ou na memória. Se alguma parte dele vier sem etiqueta, inclusive a própria lista, o valor inteiro é `EXTERNAL`. O mesmo vale para a falha de uma ferramenta dessas ou de uma com efeito, se quem a executa não disser a origem da causa: um arquivo que não se lê falha pelo conteúdo dele, e um que não se cria, pelo que já está na pasta.

**Efeito que passa pelo disco.** Um passo com efeito (classe acima de R0) que leva `EXTERNAL` muda o que as ferramentas leem depois, e um arquivo que sumiu não deixa nada com etiqueta. Por isso, daí em diante o retorno de toda ferramenta do catálogo é `EXTERNAL`. Vale também quando o passo não aconteceu: basta estar num `if` ou `for` que dado externo decidiu. Ficam de fora `calc.eval`, `ask_user` e `reader.extract`, que só dependem dos argumentos. Num replanejamento, a marca passa para o plano seguinte (`Stopped::world` e `Env::world`).

O **contexto** começa com as etiquetas do que está escrito no plano. Dentro de um `if`, soma as da condição e as das condições dos ramos anteriores, também no `else`; dentro de um `for`, as da lista inteira. No fim do bloco volta ao que era. Se o planejador leu algo `EXTERNAL`, todo passo é `EXTERNAL`.

**Garantia:** mudar só dado `EXTERNAL` nunca muda um passo que saiu sem essa etiqueta (nem a ferramenta, nem os argumentos, nem a ordem). Ela é testada com planos gerados ao acaso em `ai/ops/src/run_tests.rs`. O que ela não cobre:

- **Parar antes.** O dado externo pode fazer o plano parar no meio: um índice fora da lista, uma ferramenta que falha, um limite. Os passos limpos seguintes não acontecem. A falha leva as etiquetas do que a causou, e quem a conta ao planejador as soma ao contexto dele.
- **Um item externo onde antes não havia nenhum.** A etiqueta própria de uma lista diz quem decidiu quais itens há nela, e é quem responde a chamada que a põe. Uma pasta só com arquivos `LOCAL` dá uma lista `LOCAL`; com o primeiro arquivo externo, a lista passa a ser `EXTERNAL`.
- **O que o usuário responde depois de ver.** O "sim" a um `ask_user` com a pergunta limpa é do usuário, mesmo que um `ui.show` tenha mostrado texto externo antes: mostrar e deixar o usuário decidir é o propósito dos dois.
- **De um plano para o outro.** O que um plano mudou por causa de dado externo só o marca até o fim dele; o seguinte lê o que está gravado.

## Exemplos aceitos

Os exemplos usam o catálogo ilustrativo dos testes (`ai/ops/src/tests.rs`). As assinaturas de verdade são as dos `@tool` em `idl/optimus` (`ai/catalogo`, T-832), e a seção Ferramentas do sistema diz como o plano as vê.

```ops
plan "apagar rascunhos velhos" {
    let arquivos = files.list("rascunhos")
    for a in arquivos {
        if a.modificado < date("2026-01-01") and not (a.nome == "modelo.txt") {
            files.trash(a.caminho)
        }
    }
}
```

```ops
plan "perguntar ao documento" {
    let texto = files.read("contrato.txt")
    let r = reader.extract(texto, schema: Resposta, question: "qual é o prazo?")
    if r.encontrada {
        ui.show(panel: "texto", data: r.resposta)
    } else {
        let mostrar = ask_user("Não achei o prazo. Mostrar o arquivo?")
        if mostrar {
            ui.show(panel: "texto", data: texto)
        }
    }
}
```

```ops
plan "o primeiro arquivo, se houver" {
    let arquivos = files.list(folder: "")
    if arquivos.len() > 0 {
        let conteudo = files.read(arquivos[0].caminho)
        ui.show(panel: "texto", data: conteudo)
    }
    for pasta in ["a", "b"] {
        let dentro = files.list(pasta)
        ui.show("tabela", dentro)
    }
}
```

## Exemplos recusados

```ops-erro Expected
plan "laço livre não existe" {
    while true { status.get() }
}
```

```ops-erro Redeclared
plan "sem reatribuição" {
    let x = 1
    let x = 2
}
```

```ops-erro UnknownVariable
plan "o nome some no fim do bloco" {
    if true { let x = 1 }
    ui.show("texto", x)
}
```

```ops-erro UnknownTool
plan "ferramenta inventada" {
    shell.run("rm -rf /")
}
```

```ops-erro Argument
plan "falta argumento" {
    files.trash()
}
```

```ops-erro Mismatch
plan "tipo errado" {
    files.trash(3)
}
```

```ops-erro Mismatch
plan "condição que não é logico" {
    let s = status.get()
    if s.bateria { ui.show("texto", "x") }
}
```

```ops-erro NestedCall
plan "chamada dentro da expressão" {
    for a in files.list("") { files.trash(a.caminho) }
}
```

```ops-erro UnknownMethod
plan "só existe len" {
    let x = "a"
    let y = x.upper.upper()
}
```

```ops-erro UnknownField
plan "campo que não existe" {
    let s = status.get()
    ui.show("texto", s.senha)
}
```

```ops-erro UnknownSchema
plan "esquema inventado" {
    let r = reader.extract("x", schema: Comandos)
}
```

```ops-erro NoValue
plan "ui.show não devolve" {
    let x = ui.show("texto", "a")
}
```

```ops-erro EmptyList
plan "lista vazia" {
    for x in [] { ui.show("texto", x) }
}
```

```ops-erro Date
plan "data que não existe" {
    let d = date("2026-02-30")
}
```

```ops-erro TooDeep
plan "cinco níveis" {
    if true { if true { if true { if true { if true { status.get() } } } } }
}
```

```ops-erro Token
plan "sem aritmética" {
    let x = 1 + 1
}
```

```ops-erro Expected
plan "sobra depois do plano" {
}
status.get()
```
