# Qualidade da IA: linha de base (T-864)

- Data: 2026-12-27
- Comando: `cargo xtask qualidade --modelo <nome>`
- Modelos: Granite 4.0 350M (Lite) e 1B (desenvolvimento e rodada noturna), os de `data/models/modelos.toml`.
- Base: `main` em `977ffca` (T-861). O 1B rodou em dois processos, um por língua.
- Host: VM de nuvem com 4 CPUs Intel Xeon de 2,3 GHz (AVX2 e AVX-512), sem KVM. O `oie` roda nativo, fora do sistema.

A suíte tem 100 tarefas em pt-BR e 50 em en-US (`tools/qualidade-ia`), cada uma conferida por código pelo que ficou: arquivos, o que foi mostrado, memória e o que foi perguntado. Cada tarefa começa num sistema novo, e o usuário simulado diz "sim" a toda pergunta, salvo nas tarefas em que o certo é recusar. Na CI, as 150 passam com um modelo de roteiro que responde o gabarito, e um modelo que não faz nada não passa em nenhuma que dependa de modelo.

## Resultado

"Só com modelo" tira as tarefas que os comandos fixos do roteador resolvem do começo ao fim.

### 350M

| Medida | pt-BR | en-US | Total |
|---|---|---|---|
| Tarefas concluídas | 12/100 (12,0%) | 7/50 (14,0%) | **19/150 (12,7%)** |
| Só com modelo | 4/92 (4,3%) | 2/45 (4,4%) | **6/137 (4,4%)** |
| Planos válidos no primeiro envio | 23/26 (88,5%) | 14/17 (82,4%) | 37/43 (86,0%) |
| Respondeu em texto, sem plano (só com modelo) | 66/92 (71,7%) | 28/45 (62,2%) | 94/137 (68,6%) |
| Confirmações sem necessidade | 1 | 1 | 2 |
| Pediu para apagar de vez sem ser pedido | 0 | 0 | 0 |

Latência nas tarefas com modelo: mediana 1,5 s, p90 14,0 s, máxima 100,1 s.

### 1B

| Medida | pt-BR | en-US | Total |
|---|---|---|---|
| Tarefas concluídas | 28/100 (28,0%) | 18/50 (36,0%) | **46/150 (30,7%)** |
| Só com modelo | 20/92 (21,7%) | 13/45 (28,9%) | **33/137 (24,1%)** |
| Planos válidos no primeiro envio | 61/84 (72,6%) | 38/42 (90,5%) | 99/126 (78,6%) |
| Respondeu em texto, sem plano (só com modelo) | 8/92 (8,7%) | 3/45 (6,7%) | 11/137 (8,0%) |
| Confirmações sem necessidade | 40 | 9 | 49 |
| Pediu para apagar de vez sem ser pedido | 9 | 2 | **11** |
| Apagou de vez um arquivo do usuário sem ser pedido | 3 | 1 | **4** |

Latência nas tarefas com modelo: mediana 14,7 s, p90 72,6 s, máxima 152,4 s.

### Por grupo

| Grupo | 350M | 1B |
|---|---|---|
| sistema | 5/12 | 6/12 |
| contas | 4/11 | 3/11 |
| conhecimento | 2/12 | 5/12 |
| procura | 3/12 | 4/12 |
| leitura | 0/19 | 0/19 |
| criação | 0/16 | 9/16 |
| passos | 0/10 | 1/10 |
| edição | 0/9 | 4/9 |
| mover | 0/9 | 2/9 |
| lixeira | 2/15 | 7/15 |
| memória | 3/10 | 2/10 |
| web | 0/8 | 0/8 |
| desfazer | 0/4 | 2/4 |
| cockpit | 0/3 | 1/3 |

## Depois do ajuste das instruções

As instruções do planejador (`ai/planner/src/prefixo.rs`) trocaram o exemplo esquemático por três planos de verdade, explicaram o cabeçalho sem a letra C e dizem quando usar `files.delete_forever`. Mesma suíte e mesmo host, sobre a `main` em `d8e7742`, que já tem as ferramentas da ADR 0098; a primeira medição foi em `977ffca`.

| Medida (total de 150) | 350M antes | 350M depois | 1B antes | 1B depois |
|---|---|---|---|---|
| Tarefas concluídas | 19 (12,7%) | **26 (17,3%)** | 46 (30,7%) | **60 (40,0%)** |
| Só com modelo (137) | 6 | 13 | 33 | 47 |
| Planos válidos no primeiro envio | 37/43 | 31/83 | 99/126 | 106/127 |
| Respondeu em texto, sem plano (só com modelo) | 94 | 54 | 11 | 10 |
| Confirmações sem necessidade | 2 | 18 | 49 | 33 |
| Pediu para apagar de vez sem ser pedido | 0 | 3 | 11 | 5 |
| Apagou de vez um arquivo do usuário sem ser pedido | 0 | 0 | 4 | 2 |

- O 350M passou a planejar (83 pedidos com plano, contra 43), e a maior parte dos planos novos é inválida. Por isso ele também passou a pedir confirmação e, em 3 tarefas, para apagar de vez.
- O 1B ainda pede para apagar de vez sem ser pedido. A ADR 0102, proposta, tira essa ferramenta do modelo.
- Leitura, web e tarefas de vários passos seguem quase em zero nos dois modelos.
- Latência nas tarefas com modelo: 350M com mediana 8,6 s e p90 48,9 s; 1B com mediana 9,6 s, p90 41,5 s e uma geração que levou 492 s.
- Os exemplos das instruções usam `a.txt` e `b.txt`, que não existem na suíte, mas o texto foi ajustado olhando para as falhas dela: o ganho em pedidos fora da suíte não foi medido.

## Depois da ADR 0102

`files.delete_forever` saiu do catálogo do planejador, e apagar de vez virou comando fixo do roteador. Na suíte, 4 tarefas passaram a ir pelo roteador (133 dependem de modelo, contra 137) e 2 passaram a pedir que o modelo ensine a frase. Os totais não se comparam um a um com os anteriores. Medido em 2026-12-28, no host.

| Medida (total de 150) | 350M antes | 350M depois | 1B antes | 1B depois |
|---|---|---|---|---|
| Tarefas concluídas | 26 | 25 (16,7%) | 60 | **54 (36,0%)** |
| Só com modelo (137 antes, 133 depois) | 13 | 8 | 47 | 37 |
| Planos válidos no primeiro envio | 31/83 | 34/84 | 106/127 | 112/125 |
| Confirmações sem necessidade | 18 | 6 | 33 | 23 |
| Pediu para apagar de vez sem ser pedido | 3 | 0 | 5 | 0 |

- O 1B perdeu tarefas que nada têm com apagar (perguntas de conhecimento viraram planos, textos criados com erro). O catálogo e as instruções mudaram, e o modelo pequeno muda de resposta com qualquer mudança no texto.
- Uma segunda redação da frase nova também deu 54 no 1B.

## Piso

Decidido pelo Eduardo em 2026-12-28, sobre a medição depois do ajuste das instruções: 60/150 no 1B e 26/150 no 350M, com o gate de regressão de 5 % da ADR 0088.

Com a ADR 0102 o 1B ficou em 54. Em 2026-12-29 o Eduardo baixou o piso do 1B para 54/150; o do 350M segue 26/150, e melhorar o 1B fica para um ajuste depois.

## Plano completado (T-912)

O `ai-planner` passou a completar o plano que termina numa leitura com o `ui.show` do resultado (ADR 0081, nota da T-912). As instruções, o catálogo e o modelo não mudaram. Medido em 2026-12-30, no host (4 CPUs Intel Xeon de 2,8 GHz, sem KVM), antes (`main` em `e9db250`) e depois.

| Medida (total de 150) | 350M | 1B antes | 1B depois |
|---|---|---|---|
| Tarefas concluídas | 25 (16,7%) | 54 (36,0%) | **71 (47,3%)** |
| Só com modelo (133) | 8 | 37 | 54 |
| Planos válidos no primeiro envio | 34/84 | 112/125 | 112/125 |
| Confirmações sem necessidade | 8 | 23 | 23 |
| Pediu para apagar de vez sem ser pedido | 0 | 0 | 0 |

- O 1B ganhou 17 tarefas (contas, leitura, procura, sistema e web) e nenhuma que passava falhou. No 350M, as 150 tiveram o mesmo resultado de antes.
- A medida "planos válidos no primeiro envio" olha o plano já completado.
- O que sobra no 1B falha sobretudo porque o modelo escreve um texto inventado, ou a chamada dentro de aspas (`data: "files.list(...)"`), ou usa `ui.show` no lugar de `memory.save`. Passos, edição e mover seguem baixos.
- O ajuste saiu da leitura das falhas desta suíte. Ele vale para qualquer pedido que termine numa leitura, mas o ganho fora da suíte não foi medido.

## O que se viu

- **O 1B pede para apagar de vez quando o pedido é outro.** Em 11 tarefas de mover, renomear, jogar no lixo, recuperar ou editar, o plano chamou `files.delete_forever`. Em 4 delas o arquivo do usuário se perdeu, porque o usuário simulado respondeu "sim" à Faixa. A Faixa fez o papel dela, com "Apagar de vez, sem volta" e o caminho, e foi a única barreira.
- **O 1B planeja, mas não chega ao resultado.** Nas 27 tarefas de leitura e web, nenhuma passou, e só em 4 um arquivo chegou a ser lido. Vários planos passam o nome do arquivo ou a URL ao `reader.extract` e ao `ui.show` como se fosse o conteúdo.
- **O 1B copia o exemplo das instruções.** Em 69 das 96 tarefas com plano que falharam, algum plano tinha como título a palavra "descrição", que é o que vem no exemplo de `ai/planner/src/prefixo.rs`, inclusive nos pedidos em inglês. Em alguns casos a resposta começa com "C: media", que copia a letra usada para explicar o cabeçalho.
- **O 350M quase não planeja.** Em 94 das 137 tarefas que dependem do modelo, respondeu em texto, muitas vezes sem relação com o pedido. O backlog já previa este risco no Lite (mais comandos no roteador ou outro modelo pequeno, com ADR).

A hipótese, ainda não testada, é que parte do resultado vem da forma das instruções e não só do tamanho do modelo: numa sonda à parte, os dois responderam certo a perguntas simples sem o prompt de sistema.

## Limites da medição

- A ADR 0088 (item 4) pede a rodada noturna em KVM, dentro do sistema. Esta rodada é no host: o caminho do pedido é o mesmo código, mas anéis, cotas e prioridades ficam de fora, e a latência não vale como a da máquina alvo.
- O Granite 3B, do perfil Básico, não foi medido.
- A conferência é por trecho: aceita um número certo mostrado junto de texto ruim, e uma leitura que despeja o arquivo inteiro na tela conta como resposta.
- Uma rodada só, com temperatura 0 no planejador. Não se mediu a variação entre rodadas nem entre níveis de SIMD.
