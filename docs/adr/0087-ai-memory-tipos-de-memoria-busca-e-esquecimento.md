# ADR 0087: `ai-memory`: tipos de memória, busca e esquecimento

- Status: aceita (aprovada pelo Eduardo em 2026-12-24)
- Data: 2026-12-24
- Origem: backlog do M8, T-807 (SDD v1.0, seções 12.3, 12.8 e 12.12)
- Relaciona-se com: ADR 0019, 0053 (cifra do volume), 0065 (snapshots), 0083 (`optfs`), 0084 (`oie`), 0085 (ferramentas)

## Contexto

O SDD pede quatro tipos de memória (episódica, semântica, perfil e procedimental), um índice HNSW próprio com embeddings locais, e que o usuário possa perguntar "o que você sabe sobre mim?", ver, editar e apagar qualquer item. Falta decidir o que é guardado sem pedir, por quanto tempo, como a busca funciona sem ponto flutuante e o que "apagar" quer dizer num sistema de arquivos com snapshots.

## Decisão

1. **O que entra no M8:** episódica, perfil e semântica. A procedimental (habilidades) fica para o M13, onde o roadmap a põe.
2. **Todo item tem** identificador, tipo, data, etiquetas de origem (ADR 0085), de onde veio (pedido, arquivo ou página) e texto de até 4 KiB. A etiqueta nunca é removida.
3. **Origem `EXTERNAL` nunca vira instrução.** `Recall@1`, a interface que o planejador usa, só devolve itens **sem** `EXTERNAL`; dos outros, informa quantos existem. Eles só saem por `memory.search`, uma ferramenta, com a etiqueta, e seguem as regras da ADR 0085.
4. **Episódica:** o pedido, o plano, o resultado de cada passo e a resposta. Guardada por padrão, por 90 dias. O usuário pode pausar a gravação ou mudar o prazo.
5. **Perfil:** só o que o usuário afirma e confirma. A IA pode propor ("quer que eu lembre que você prefere respostas curtas?"), nunca deduzir e gravar em silêncio. Sem prazo.
6. **Semântica:** documentos das pastas que o usuário escolher indexar; nenhuma por padrão. A indexação roda em segundo plano (prioridade 40).
7. **Embeddings:** o `oie` devolve vetores de 384 dimensões já em 8 bits, por `optimus.ai.Embed@1`. A distância é um produto escalar de inteiros, então o `ai-memory` não usa ponto flutuante e fica com `forbid(unsafe_code)`.
8. **Busca:** HNSW próprio somado a busca por palavras (BM25 em ponto fixo). No Lite só há a busca por palavras, porque o modelo de embeddings não cabe no orçamento (ADR 0088). O índice é derivado: se estiver corrompido ou faltar, é refeito dos itens.
9. **Armazenamento:** `/data/ai`, no volume cifrado, em segmentos somente-anexo. O índice fica à parte.
10. **Apagar é apagar.** `memory.forget` remove o item, regrava o segmento sem ele, tira-o do índice e descarta os snapshots automáticos da IA que ainda o contenham. Se um snapshot feito pelo usuário o contém, a resposta diz isso e pergunta. O `auditd` registra que houve um esquecimento, sem dizer o quê.
11. **"O que você sabe sobre mim?"** abre um painel com os itens por tipo, a data e a origem, montado pelo `ai-exec` com `memory.list`, sem passar pelo modelo. Assim a lista é o que está gravado, não o que o modelo conta.

## Alternativas consideradas

- **Só busca por palavras no M8:** corta o codificador, o índice e um modelo. Mas "aquele contrato do galpão" não acha "locação do armazém", e o roadmap do M8 inclui a memória. Mantida como o caminho do Lite e como reserva se a T-828 atrasar.
- **Guardar nada por padrão:** mais privado, mas a IA esqueceria a conversa a cada boot e o SDD descreve a episódica como parte do sistema. A escolha fica visível e reversível.
- **Extrair o perfil das conversas automaticamente:** o SDD fala em "preferências confirmadas pelo usuário". Rejeitada.
- **Apagar por marca, sem regravar:** o texto continuaria no disco. Rejeitada.

## Consequências

- O `ai-memory` concentra os dados mais pessoais do sistema. Não tem rede, e só o `ai-exec` (ferramentas) e o planejador (`Recall@1`) o alcançam.
- Esquecer pode custar uma regravação de segmento e um `reclaim` do OptFS (ADR 0065), que varre o volume. É raro e pode rodar em segundo plano, mas a resposta só diz "apagado" quando termina.
- Qualquer mudança no que está acima exige ADR nova.

## Decisões aprovadas

1. Conversas guardadas por padrão, no volume cifrado, por 90 dias, com pausa.
2. Perfil só com confirmação do usuário.
3. O planejador nunca recebe memória de origem `EXTERNAL`.
4. Habilidades (memória procedimental) no M13.

## Notas de implementação (T-848, 2026-12-26)

- O episódio é gravado pelo `ai-exec` por `Memory.record`, método de `memory.oidl` que não é ferramenta. O "resultado de cada passo" é a linha do passo no cartão (o que era e como terminou), não o valor devolvido.
- Um pedido que usou alguma ferramenta `memory.*` não vira episódio: a cópia sobreviveria ao `forget`. Depois de um `memory.forget`, o `ai-exec` também solta a conversa que tem em RAM. Outra conversa que cite o mesmo conteúdo é outro item, e precisa ser esquecida à parte.
- Todo `memory.save` de um plano pede o sim do usuário com o texto inteiro (item 5), porque o texto do plano é escrito por um modelo. Desde a ADR 0103 a pergunta é do `policyd`, na Faixa.
- O `Recall@1` devolve, além do que a busca acha, os itens do perfil, sempre sem `EXTERNAL`.
- "Apagar é apagar": o `forget` pede ao `optfs` que descarte **todos** os snapshots automáticos da IA (`Directory.drop_ai_snapshots`, só para quem tem `/data/ai` com escrita), sem procurar em quais o item está. Snapshot automático da IA é o que tem nome começado por `ia-` (`optfs::AI_SNAPSHOT`); a T-845 tem de criar os dela com esse prefixo. A consequência é que, depois de um `forget`, as ações anteriores da IA em arquivos deixam de poder ser desfeitas.
- Ainda não há como o usuário criar snapshot, então a pergunta sobre o snapshot dele (item 10) não existe no M8.
- A biblioteca tem a pausa e o prazo do item 4, mas o catálogo de ferramentas é fixo (ADR 0085) e o usuário os muda por conversa, com `memory.recording` e `memory.retention` (ADR 0098).
- O registro do esquecimento no `auditd` é o do `policyd` ao autorizar o `memory.forget`, sem o texto.
- O painel do item 11 é a tabela do `ui.show`, com o tipo por extenso, a data e a coluna `origem`.
- A memória guarda até 4096 itens e 2 MiB de texto, para caber na cota do serviço (5 MiB). Cheia, a episódica mais antiga sai antes dos 90 dias.

## Notas de implementação (T-849, 2026-12-27)

- O índice fica em `/data/ai/vetores`: um registro de 400 bytes por item (número, vetor e resumo), atrás de um cabeçalho com o vetor de um texto fixo. Registro estragado é zerado e o item é codificado de novo; se o codificador de hoje não dá mais o vetor do cabeçalho, o índice inteiro é refeito. O grafo HNSW não vai ao disco: é montado na RAM, um item por volta do laço.
- `forget`, prazo vencido e falta de lugar zeram o registro antes de regravar o segmento, também quando o codificador ainda não respondeu neste boot.
- A busca junta as duas filas (palavras e significado) pela posição de cada item nelas. Pelo significado entra quem tem cosseno de pelo menos 0,76 e até 0,04 abaixo do melhor. Nas frases de referência do Granite Embedding o documento certo fica de 0,80 a 0,85 e há errados até 0,81, então o corte reduz o ruído mas não o elimina; a T-864 é onde ele se mede.
- O `ai-memory` só procura o `Embed@1` depois da primeira busca, porque a primeira chamada faz o `modeld` carregar os modelos. Sem resposta, ou com erro, a busca segue por palavras e a tentativa seguinte espera o dobro (10 s a 10 min). Com os modelos reais isso vale até a ADR 0097.
- Gate de recall (`cargo test -p ai-memory`): 4096 vetores sintéticos em 512 assuntos, recall@10 contra a busca exata de pelo menos 95 %, também depois de tirar metade e repor. Medido: 97 % nos três, com umas 1750 comparações por consulta em vez de 4096.
- A cota passou de 5 para 10 MiB. Memória cheia (2 MiB de texto e 4096 vetores), medida no host: 4,9 MiB de heap, 5,1 no pico da busca.
- A memória semântica dos itens 1 e 6 (documentos das pastas que o usuário escolher) não faz parte da T-848 nem da T-849: a busca por significado vale para os itens que já existem.

