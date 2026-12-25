# OPS v1 (Optimus Plan Script)

A linguagem em que o `ai-planner` diz ao `ai-exec` o que fazer (SDD v1.0, 12.2 a 12.5; ADR 0020 e ADR 0085). O leitor e a checagem de tipos são a crate `ai/ops`. Os blocos `ops` e `ops-erro` deste arquivo são testes: os primeiros têm de ser aceitos e os segundos recusados com o erro indicado.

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

Os cinco primeiros são conferidos antes de rodar. O tamanho das listas que as ferramentas devolvem e o número de passos dependem dos dados, então o interpretador (T-833) os confere durante a execução e para o plano no limite.

## Tipos

`texto`, `numero`, `logico`, `data`, `lista<T>` e `registro`. Não há conversão implícita.

- Uma lista escrita no plano tem pelo menos um item, todos do mesmo tipo simples (`texto`, `numero`, `logico` ou `data`).
- `==` e `!=` comparam dois valores simples do mesmo tipo. `<`, `<=`, `>` e `>=` comparam dois `numero` ou duas `data`.
- `and`, `or` e `not` pedem `logico`; a condição de um `if` também.
- `x.len()` vale para `lista` e `texto` (em caracteres). `lista[i]` pede um `numero` inteiro a partir de 0; fora da lista, o passo falha na execução.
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

## Origem

As etiquetas de origem, o fluxo implícito e o contexto do planejador são os itens 4 a 7 da ADR 0085 e entram com o interpretador (T-833). Não há sintaxe para isso: o plano não escolhe nem apaga etiqueta.

## Exemplos aceitos

Os exemplos usam o catálogo ilustrativo dos testes (`ai/ops/src/tests.rs`). As assinaturas de verdade são as dos `@tool` em `idl/optimus` (`ai/catalogo`, T-832), e a ponte entre os tipos delas e os do plano entra com o `ai-exec` (T-833).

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
