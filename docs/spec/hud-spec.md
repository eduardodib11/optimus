# HUD Spec v1

Esquema do JSON com que a IA descreve um painel para o `cockpit` (SDD v1.0, 4.2, 11.3 e 11.4; ADR 0023 e ADR 0077). O validador é a crate `lib/ohud` (leitor JSON em `lib/ojson`); o que está aqui e o que o validador aceita são a mesma coisa, e os exemplos de `lib/ohud/testdata/` são os testes e as sementes do fuzz. Mudar qualquer campo exige mudar este arquivo, o validador, o `cockpit` e a versão `hud` (ADR 0077, item 10).

A spec é entrada hostil: o texto vem de um modelo que pode ter sido manipulado por injeção de prompt. Por isso o esquema é fechado e o validador **recusa a spec inteira** na primeira violação: nada é desenhado pela metade.

## Regras gerais

- **JSON estrito** (RFC 8259) em UTF-8: sem comentário, sem vírgula sobrando, sem BOM. O documento tem no máximo **64 KiB** e **8 níveis** de objeto e vetor.
- **Sem ponto flutuante.** Número é inteiro de 64 bits ou decimal de até 18 dígitos, com expoente de módulo até 18; o validador guarda mantissa e escala (`1.50` e `1.5` são iguais). `NaN`, `Infinity` e números maiores são recusados.
- **Campos fechados.** Chave desconhecida, chave repetida no mesmo objeto, `tipo` desconhecido, `hud` diferente de `1` e valor enumerado fora da lista recusam a spec. A ordem das chaves é livre.
- **Textos.** Os limites são em bytes UTF-8 já sem os escapes. Nenhum texto pode ter caractere de controle (C0, DEL, C1; `\n` e `\t` só em `text.texto` e `markdown.texto`), separador de linha ou parágrafo (U+2028, U+2029), nem controle de direção (U+061C, U+200E, U+200F, U+202A a U+202E, U+2066 a U+2069) ou U+FEFF: são os caracteres usados para forjar texto na tela.
- **Estilo só semântico.** Não existe cor, fonte, posição em pixels nem tamanho absoluto. A spec escolhe `enfase` e `nivel`; o tema traduz. As cores e formas da Faixa de Confiança e do modo Alerta não existem no vocabulário, então um painel não consegue imitá-las.
- **Nada de URL.** Nenhum campo é endereço, e nenhum componente abre conexão. Dados que não são texto curto chegam por **token de leitura** (`fonte`).
- **Identificadores.** `id` de spec e de painel: `[A-Za-z0-9._-]`, de 1 a 64 bytes; os `id` de painel são únicos na spec. Nome de token (`fonte`): `[a-z][a-z0-9_]{0,15}`. Uma spec cita no máximo 16 tokens distintos.

## Documento

| Campo | Tipo | Obrigatório | Regra |
|---|---|---|---|
| `hud` | inteiro | sim | `1` |
| `id` | texto | sim | Identificador. Uma spec nova com o mesmo `id` substitui a anterior. |
| `titulo` | texto | sim | 1 a 256 bytes, uma linha |
| `layout` | texto | sim | `coluna`, `linha` ou `grade` |
| `paineis` | vetor | sim | de 1 a 32 objetos de painel |

## Painel

Todo painel tem `tipo` (obrigatório) e aceita `id` e `titulo` (1 a 256 bytes, uma linha). Os demais campos dependem do tipo. `enfase` é sempre `normal` (padrão), `sucesso`, `aviso` ou `perigo`.

| `tipo` | Campos | Observações |
|---|---|---|
| `text` | `texto` (obrigatório, até 4 KiB), `nivel` (`titulo`, `subtitulo`, `corpo` padrão, `legenda`), `enfase` | Texto puro. |
| `markdown` | `texto` (obrigatório, até 16 KiB) | Subconjunto do CommonMark (títulos, ênfase, listas, citação, código, tabelas). Link aparece como texto, sem navegação. **Imagem não existe**: qualquer `![` recusa a spec. |
| `table` | `colunas` (1 a 64 textos de até 256 bytes), `linhas` (até 1000 vetores, cada um com uma célula por coluna), ou `fonte` | Célula: texto de até 4 KiB, número ou `null`. Ou `colunas` e `linhas` juntas, ou só `fonte`. |
| `list` | `itens` (obrigatório, 1 a 256 textos de até 4 KiB), `ordenada` (booleano) | |
| `metric` | `rotulo` (obrigatório), `valor` (número), `unidade` (até 32 bytes), `variacao` (número), `enfase`, ou `fonte` | Ou `valor` (e `variacao`), ou `fonte` (que traz os dois); `unidade` vale nos dois casos. |
| `progress` | `rotulo`, `enfase` e **um** entre `fracao` (número de 0 a 1), `indeterminado` (só `true`) e `fonte` | Mais de um, ou nenhum, recusa. |
| `chart` | `grafico` (obrigatório: `linha`, `barras`, `area`), `series`, `rotulos`, ou `fonte` | `series`: de 1 a 8 objetos `{nome, pontos}` com de 1 a 2000 números, todos com o mesmo número de pontos. `rotulos` (textos), se houver, tem um por ponto. Com `fonte`, não há `series` nem `rotulos`. Cada série é desenhada à parte; `linha` e `area` mostram os últimos 120 pontos numa escala que inclui o zero, e `barras` os últimos 32. |
| `timeline` | `eventos` (1 a 256 objetos `{hora, texto, enfase}`) | `hora`: segundos Unix, de 0 a 253402300799 (até 9999-12-31). |
| `file-grid` | `fonte` (obrigatório) | As entradas vêm do token (uma tabela de diretório). |
| `form` | `id` (obrigatório), `campos` (1 a 32), `enviar` (rótulo do botão, até 64 bytes) | Veja abaixo. |
| `image` | `fonte` e `descricao` (obrigatórios) | Só por token, já decodificada em `ARGB8888`; o `cockpit` não decodifica PNG nem JPEG. `descricao` serve aos leitores de tela. |
| `media` | `midia` (`audio` ou `video`), `fonte` (quadro de capa), `descricao` (obrigatórios), `controles` | `controles`: sem repetição, entre `tocar`, `pausar`, `parar`, `anterior`, `proximo`. Cada controle vira um pedido ao `ai-exec`; tocar áudio e vídeo depende do `audiod` (fora do M7). |

O componente `map` fica para depois da v1.

### Campos de formulário

Cada campo é um objeto `{nome, rotulo, tipo, obrigatorio, ...}`. `nome` (`[a-z][a-z0-9_]{0,31}`) é único no formulário e é o nome do valor no pedido ao `ai-exec`.

| `tipo` | Campos extras | Valor que o `cockpit` entrega |
|---|---|---|
| `texto` | `max` (inteiro de 1 a 4096; padrão 256) | texto até `max` bytes |
| `numero` | `min`, `max` (números; `min` ≤ `max`) | número |
| `escolha` | `opcoes` (obrigatório, 1 a 32 textos de até 64 bytes, distintos) | uma das opções |
| `marca` | — | booleano |
| `data` | — | `AAAA-MM-DD` |

Enviar o formulário gera um pedido novo ao `ai-exec` com o `id` da spec, o `id` do painel e os valores tipados. O `cockpit` nunca chama outro serviço por causa de um formulário (ADR 0077, item 8).

No modo Tarefa o formulário é editado pelo teclado: Tab (ou as setas para cima e para baixo) move o foco, as setas para os lados e o espaço trocam a opção, o espaço marca a caixa e Enter envia. O envio confere obrigatoriedade, intervalo do número e a data. O digitado fica enquanto uma spec de mesmo `id` mantiver os mesmos campos. Até o `ai-exec` existir (M8), o pedido montado não é entregue a ninguém e o cartão diz isso.

## Tokens de leitura

`fonte` é o **nome local** de uma capability de leitura que quem manda a spec entrega junto (até 16). O validador só confere a forma do nome; quem resolve é o `cockpit`, e token ausente ou de tipo errado vira um painel de erro, não falha da spec (item 6). Os dois tipos da v1:

- `instantaneo`: um `MemoryObject` só leitura com uma tabela, uma série ou uma imagem (`ARGB8888`) num formato binário fixo;
- `fluxo`: um endpoint de `optimus.hud.Feed@1` com `ler(cursor)`, para dados que mudam.

### Formato binário (T-746)

O bloco do `instantaneo`, que é também o dos dados do `fluxo`, é little-endian e conferido por inteiro (`ohud::token`): qualquer violação recusa o bloco (`BadToken`). Cabeçalho de 16 bytes: `HUDT`, um byte de versão (`1`), um de tipo, dois zeros e dois `u32`.

| Tipo | Os dois `u32` | Corpo | Limites |
|---|---|---|---|
| 1, tabela | colunas, linhas | um nome por coluna (`u16` de tamanho e UTF-8); depois as células, linha a linha: um byte (`0` vazia; `1` texto, como o nome; `2` número, `i64` de mantissa e `u8` de escala) | 64 KiB; 1 a 64 colunas; até 2000 linhas; nome até 256 bytes, texto até 4 KiB; escala até 18; texto com as mesmas proibições da spec (uma linha) |
| 3, imagem | largura, altura | `largura × altura` pixels `ARGB8888` (o alfa é ignorado) | 1 a 512 por lado |

Uma série de gráfico é uma coluna só de números, com o nome da coluna (até 8; as outras colunas são ignoradas). `metric` lê a primeira linha: coluna 1 o valor, coluna 2 (opcional) a variação. `progress` lê a primeira célula (0 a 1).

O `cockpit` copia o bloco na entrega (o que o dono escrever depois não aparece) e guarda no máximo 2 MiB de tokens somados (`Limit`). Os tokens valem para a próxima spec do mesmo cliente, aceita ou não.

No `fluxo`, `ler(cursor)` devolve o cursor novo em 8 bytes e, se algo mudou desde `cursor`, um bloco (até 4088 bytes). O `cockpit` lê uma vez por segundo, só os fluxos da spec na tela, com prazo de 50 ms; depois de uma falha mostra o painel sem dados e tenta de novo em 5 s.

Cada componente usa `fonte` assim: `table`, `chart`, `file-grid`, `image` e `media` esperam um `instantaneo`; `metric` e `progress` aceitam `instantaneo` ou `fluxo`.

## Sugestões (`Hud` 1.1)

Fora da spec, quem tem o `Hud@1` pode mandar `sugerir(texto)` (ADR 0091, item 9; T-877): o `cockpit` mostra o texto na barra de atalhos, marcado "IA", e o clique só preenche o campo da Conversa. O texto tem até 80 caracteres, sem quebra de linha nem caractere invisível; fora disso é `BadSpec`. Guardam-se as 2 últimas, até o usuário enviar um pedido; texto vazio as larga.

## Erros

`ohud::Error` diz *o quê* e *onde no esquema*, nunca devolve texto do documento (o modelo não escolhe o que aparece em log):

| Erro | Quando |
|---|---|
| `Json(erro)` | tamanho, profundidade, gramática, número ou texto do JSON |
| `Version` | `hud` diferente de 1 |
| `UnknownField`, `DuplicateField` | chave que o esquema não conhece, ou repetida |
| `Missing(campo)` | campo obrigatório que falta |
| `UnknownType`, `UnknownValue(campo)` | `tipo` ou valor enumerado desconhecido |
| `WrongType(campo)` | tipo JSON diferente do esperado |
| `Limit(campo)` | passou de um limite desta página |
| `Invalid(campo)` | regra de conteúdo (caractere proibido, vazio, repetido, combinação de campos) |

## Memória do validador

A árvore devolvida usa `alloc`, proporcional à entrada: no pior caso, uma tabela de 1000 × 64 células tem de caber nos 64 KiB do documento (cada célula custa pelo menos 2 bytes na entrada), então a spec validada passa de poucos MiB. O `cockpit` guarda no máximo 8 specs vivas (ADR 0077, item 9).
