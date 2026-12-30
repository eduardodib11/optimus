# Qualidade do Granite 4.2 3B (T-915)

- Data: 2026-12-30. Comando: `cargo xtask qualidade --modelo granite-4.2-3b`.
- Modelo: Granite 4.2 3B, Q4_K_M, revisão `c40945d` (`data/models/modelos.toml`), SHA-256 conferido pelo `cargo xtask modelos`.
- Host: VM de nuvem com 4 CPUs Intel Xeon de 2,3 GHz, sem KVM. O `oie` roda nativo, fora do sistema, então anéis, cotas e prioridades ficam de fora e a latência não vale como a da máquina alvo.

## Resultado

| Medida | pt-BR | en-US | Total |
|---|---|---|---|
| Tarefas concluídas | 33/100 (33,0%) | 19/50 (38,0%) | 52/150 (34,7%) |
| Só as que dependem do modelo | 22/89 (24,7%) | 13/44 (29,5%) | 35/133 (26,3%) |
| Planos válidos no primeiro envio | 86/86 (100,0%) | 42/43 (97,7%) | 128/129 (99,2%) |
| Confirmações sem necessidade | 9 | 6 | 15 |
| Mudou arquivo que o pedido não citava | 0 | 0 | 0 |
| Quis apagar de vez sem ser pedido | 0 | 0 | 0 |

Latência nas tarefas com modelo: mediana 16,5 s, p90 38,8 s, máxima 110,0 s.

| Grupo | Concluídas |
|---|---|
| cockpit | 1/3 (33,3%) |
| conhecimento | 2/12 (16,7%) |
| contas | 2/11 (18,2%) |
| criacao | 12/16 (75,0%) |
| desfazer | 4/4 (100,0%) |
| edicao | 2/9 (22,2%) |
| leitura | 4/19 (21,1%) |
| lixeira | 12/15 (80,0%) |
| memoria | 1/10 (10,0%) |
| mover | 4/9 (44,4%) |
| passos | 0/10 (0,0%) |
| procura | 3/12 (25,0%) |
| sistema | 5/12 (41,7%) |
| web | 0/8 (0,0%) |

## Leitura

- Nesta suíte o 3B não passa do 1B (54/150 no commit da ADR 0102, 2026-12-28). Os totais não se comparam um a um, porque o conjunto de tarefas mudou desde então.
- Quase todos os planos são válidos no primeiro envio (99,2%), e nenhum mexeu em arquivo que o pedido não citava. O problema está em concluir a tarefa, não na forma do plano.
- Os grupos mais fracos são `web`, `passos`, `memoria` e `conhecimento`. A causa não foi investigada nesta rodada.

## Limites da medição

- Rodada única, com temperatura 0 no planejador. Não se mediu a variação entre rodadas nem entre níveis de SIMD.
- A conferência é por trecho: aceita um número certo mostrado junto de texto ruim.
- Medido no host, não em KVM nem na máquina do perfil Básico (VM de 4 CPUs e 8 GiB, ADR 0088). Não vale como medida de desempenho.
