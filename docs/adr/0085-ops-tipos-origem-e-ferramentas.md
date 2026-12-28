# ADR 0085: OPS: tipos, propagação de origem e catálogo de ferramentas

- Status: aceita (aprovada pelo Eduardo em 2026-12-24)
- Data: 2026-12-24
- Origem: backlog do M8, T-805 (SDD v1.0, seções 12.2 a 12.5)
- Relaciona-se com: ADR 0012 e 0033 (OIDL e `@tool`, que esta emenda), 0019, 0020 (OPS), 0077 (HUD Spec), 0083, 0086

## Contexto

A ADR 0020 fixou o que o OPS é: tipado, sem laço livre, com chamadas de ferramenta e `ask_user`. Faltam a gramática concreta, os limites e, o mais importante, as regras de propagação da origem. O SDD diz que "um valor derivado de `EXTERNAL` continua `EXTERNAL`", mas não trata de dois casos em que a origem se perde: uma condição sobre dado externo que decide se um passo roda, e um plano escrito por um modelo que já leu texto externo.

O `@tool` do OIDL hoje só leva `risk` e `desc`.

## Decisão

1. **Linguagem** (gramática completa em `docs/spec/ops.md`, na T-831). Instruções: `let`, `if`/`else`, `for x in lista`, chamada de ferramenta, `ask_user` e `ui.show`. Tipos: `texto`, `numero` (decimal exato, como o da HUD Spec), `logico`, `data`, `lista<T>` e `registro`. Sem ponto flutuante, função, recursão nem reatribuição. O texto aceita o exemplo do SDD 12.4.
2. **Limites**, conferidos antes de rodar: 16 KiB de plano, 64 instruções, aninhamento 4, listas de até 256 itens, 512 passos executados. Passar de um limite recusa o plano inteiro.
3. **Checagem antes do primeiro passo.** O `ai-exec` confere tipos, nomes, argumentos e a existência de cada ferramenta. Um plano com erro volta ao planejador com a mensagem e gasta um replanejamento. Nenhum passo roda de um plano inválido.
4. **Origem é um conjunto de etiquetas por valor.** Um valor derivado leva a união das etiquetas dos operandos. Registro e lista guardam a etiqueta de cada campo ou item; a do todo é a união.
5. **Fluxo implícito.** Dentro de um `if` cuja condição tem `EXTERNAL`, ou de um `for` sobre uma lista `EXTERNAL`, **todo passo conta como `EXTERNAL`**, mesmo com argumentos limpos. Sem isso, um e-mail poderia decidir se um arquivo vai para a lixeira.
6. **Etiqueta do contexto do planejador.** Os textos escritos no plano levam `AI` mais a união das etiquetas de tudo o que o planejador leu para escrevê-lo. Com contexto limpo (pedido `USER`, instruções `SYSTEM`, memória e arquivos sem `EXTERNAL`), a política trata o argumento como vindo do usuário. Se o planejador leu qualquer campo `EXTERNAL`, o plano inteiro fica `EXTERNAL`, e todo passo R2 passa a pedir confirmação.
7. **O planejador vê forma, não conteúdo.** Um valor `EXTERNAL` entra no contexto dele como referência com tipo e tamanho (`$v3: Resumo, urgentes: 2 itens`). Números, datas e lógicos aparecem com valor, e já contaminam o contexto pelo item 6. Texto de leitor só entra se o pedido precisa (por exemplo, "e o que ele diz sobre o prazo?"), com o papel `dado`, até 2 KiB por campo, e contamina. Texto externo cru não entra nunca.
8. **Leitor.** `reader.extract(fonte, esquema)` devolve um registro de um catálogo fechado de esquemas, seis na v1: resumo, fatos, pessoas e contatos, datas e compromissos, tabela e resposta a uma pergunta. Cada texto tem até 2 KiB. Todo campo sai `EXTERNAL` se a fonte é `EXTERNAL`.
9. **`@tool` ganha dois campos** (emenda à ADR 0033, itens 1 e 2): `name = "files.list"`, o nome que o plano usa, e `origin`, a etiqueta do retorno (`SYSTEM`, `LOCAL`, `EXTERNAL` ou `stored`, a que está gravada no arquivo ou na memória). O `oidlc` passa a exigir:
   - `name` único em todo o catálogo e `origin` em toda ferramenta;
   - nenhum `handle` em parâmetro ou retorno de ferramenta;
   - em método R2 ou R3, o primeiro parâmetro `auth: u64`, a autorização da ADR 0086, que não aparece no esquema mostrado ao planejador;
   - R4 recusado: uma ferramenta dessas não pode existir.
10. **Catálogo do M8:**

    | Ferramenta | Classe | Quem serve | Origem do retorno |
    |---|---|---|---|
    | `status.get`, `time.now` | R0 | `statd`, `timed` | `SYSTEM` |
    | `calc.eval` (decimal exato) | R0 | `ai-exec` | a dos argumentos |
    | `files.list`, `files.search`, `files.read` | R0 | `optfs` | gravada |
    | `files.create`, `files.restore` | R1 | `optfs` | `SYSTEM` |
    | `files.write`, `files.move`, `files.trash` | R2 | `optfs` | `SYSTEM` |
    | `files.delete_forever`, `files.trust` | R3 | `optfs` | `SYSTEM` |
    | `memory.search`, `memory.list` | R0 | `ai-memory` | gravada |
    | `memory.save` | R1 | `ai-memory` | `SYSTEM` |
    | `memory.forget` | R2 | `ai-memory` | `SYSTEM` |
    | `web.fetch` | R2 | `fetchd` | `EXTERNAL` |
    | `ui.mode` | R1 | `cockpit` | `SYSTEM` |

    **Nota de 2026-12-27 (T-863):** a ADR 0100, item 2, acrescentou `files.undo` (R3, `optfs`, `SYSTEM`). Só o `ai-exec` a chama, quando o usuário pede "desfazer"; o catálogo do planejador não a tem.

    Nomes de arquivo também são texto que alguém escolheu: `files.list` devolve cada nome com a etiqueta do arquivo. `files.create` nunca sobrescreve.
    A ADR 0098 acrescentou `memory.recording` e `memory.retention`, R2, servidas pelo `ai-memory`, com retorno `SYSTEM`. A ADR 0103 passou `memory.save`, `memory.forget` e `memory.retention` para R3.
11. **Catálogo fixo na imagem.** O `oidlc` gera, no build, o esquema que o planejador vê, o que o `policyd` usa e a ligação que o `ai-exec` chama. Ferramenta instalada em tempo de execução é assunto do M11.

## Alternativas consideradas

- **Recusar `if` sobre dado externo:** elimina o fluxo implícito, mas mata o exemplo do próprio SDD ("se há urgentes, pergunte"). Rejeitada.
- **Uma etiqueta só, a mais fraca:** mais simples, mas "veio de `LOCAL` e `AI`" e "veio de `EXTERNAL`" pedem mensagens diferentes na confirmação. Rejeitada; um conjunto cabe em 5 bits.
- **Mostrar ao planejador os resumos do leitor sem marcar o contexto:** é a leitura mais solta do SDD 12.3, e um resumo pode repetir a instrução escondida no original. Rejeitada.
- **Esquemas do leitor escritos pelo planejador:** mais flexível; fica para depois da avaliação do catálogo fechado.

## Consequências

- Pedidos que seguem de conteúdo externo pedem mais confirmações. É o preço escolhido: erra para o lado de perguntar.
- As interfaces existentes não mudam; nenhuma usa `@tool` hoje.
- O `oidlc` ainda não aceita `vec` em parâmetro. As ferramentas do M8 recebem um item por chamada (o plano repete com `for`); se alguma precisar de lista, a T-832 acrescenta o suporte.
- `ai/ops` (parser, tipos e interpretador) é `forbid(unsafe_code)`, sem E/S, testável no host e alvo de fuzz.
- Qualquer mudança no que está acima exige ADR nova.

## Decisões aprovadas

1. Origem como conjunto de etiquetas, com fluxo implícito e contexto contaminado.
2. O planejador vê forma e tamanho; texto do leitor só quando o pedido precisa, e contamina.
3. Os campos novos do `@tool` e o parâmetro `auth` em R2 e R3.
4. O catálogo de ferramentas do M8 e as classes de cada uma.

## Notas de implementação (T-833, 2026-12-25)

- O interpretador é `ops::run`; quem executa os passos implementa `ops::Host`. Cada passo sai com as etiquetas de cada argumento e as do contexto. As regras completas estão em `docs/spec/ops.md`, seção Origem.
- **Itens 4 e 10 juntos:** a "origem do retorno" do catálogo é o que a ferramenta acrescenta. O retorno leva também as etiquetas dos argumentos e do contexto, porque deriva deles: se um texto externo escolhe qual arquivo local é lido, o conteúdo lido é `LOCAL` e `EXTERNAL`.
- `lista[i]` leva as etiquetas da lista inteira. Só com a do item, um arquivo externo a mais na pasta trocaria o arquivo local que está numa posição, sem deixar marca.
- Um passo com efeito que leva `EXTERNAL`, ou que está num bloco que dado externo decidiu (tenha acontecido ou não), torna `EXTERNAL` o retorno das ferramentas dali em diante no mesmo plano. Sem isso, uma página decidiria se um arquivo ainda está na pasta e, pela contagem dela, o que o plano apaga depois. `ops::Tool::effect` diz quais têm efeito: toda classe acima de R0.
- O contexto nunca é vazio: começa com as etiquetas do que está escrito no plano (item 6). Contexto do planejador não informado vale `EXTERNAL`.
- Uma parada no meio leva as etiquetas do que a causou, para o replanejamento somar ao contexto do planejador. O dado externo ainda pode fazer um plano parar antes; não pode mudar um passo limpo.
- Além dos limites do item 2, há um teto de 2²⁰ de trabalho entre os passos: laços vazios aninhados não gastam passos e, sem ele, prenderiam o `ai-exec`.

## Notas de implementação (T-841, ponte, 2026-12-25)

- A ponte entre o catálogo e o OPS é `ai/exec/src/ponte.rs`. Os detalhes dos tipos estão em `docs/spec/ops.md`, seção Ferramentas do sistema.
- **Item 6:** o que dado externo já mudou vale também para o plano seguinte do mesmo pedido: `Stopped::world` sai de um e `Env::world` entra no outro.
- **Item 6:** o `FIM` do `ai-planner` leva a origem de tudo o que entrou no modelo, memória inclusive, que o `ai-exec` não vê. Ele a soma à do que mandou no contexto. Sem etiqueta, vale `EXTERNAL`.
- **Item 7:** num replanejamento, um texto, uma lista ou um registro com `EXTERNAL` vai só com tipo e tamanho; sem `EXTERNAL`, vai o conteúdo de até 1 KiB. Um valor maior vai só com a forma: um modelo tomaria o pedaço pelo todo. Um passo que mudou algo vai como `já feito`, e o `ai-exec` recusa o mesmo passo num plano seguinte do mesmo pedido, a não ser que outro passo tenha mexido no mesmo arquivo depois. O texto do leitor ainda não vai ao planejador em nenhum caso: falta quem decida que o pedido precisa dele.
- `calc.eval` roda no próprio `ai-exec`, mas passa pelo `policyd` como as outras. As contas são exatas; o resultado que não termina em decimal começa por `≈`. Um número que tanto pode ser milhar quanto decimal (`1.000`) é recusado.
