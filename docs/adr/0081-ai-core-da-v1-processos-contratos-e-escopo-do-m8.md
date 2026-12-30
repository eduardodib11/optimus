# ADR 0081: AI Core da v1: processos, contratos e escopo do M8

- Status: aceita (aprovada pelo Eduardo em 2026-12-24)
- Data: 2026-12-24
- Origem: backlog do M8, T-801 (SDD v1.0, seções 4.2, 4.3, 12.1, 12.2, 12.7 e 19)
- Relaciona-se com: ADR 0019 (separação da IA), 0020 (OPS), 0023 e 0077 (HUD Spec), 0034 (`svcmgr`), 0068 (item 7, IA sem rede), 0074 (Faixa), 0082 a 0090
- Alterada por: ADR 0057 (item 10: a imagem A/B sai do M10; Secure Boot, TPM e chaves de verdade continuam lá)

## Contexto

O SDD diz o que cada processo de IA faz e o que ele pode tocar, mas não diz quem chama quem. A tabela 12.1 dá ao `ai-planner` "nenhuma ação" e só o `oie` e a memória; o fluxo 4.2 diz que ele "gera um plano". Se o planejador pudesse enviar o plano ao `ai-exec`, teria uma capability para pedir ação. Também falta dizer o que entra no M8: o roadmap (seção 19) lista "`oie` em CPU, router, planner, reader, exec, política e memória", e a seção 12 descreve bem mais que isso.

Hoje não existem `policyd`, `auditd`, `optfs` como serviço, nem provedor de estado do sistema. O `lib/optfs` só roda dentro do `drvcli`, um serviço de teste. Sem eles o AI Core não tem o que chamar nem onde guardar nada.

## Decisão

1. **O `ai-exec` conduz; os modelos só respondem.** O `ai-planner` e o `ai-reader` nunca recebem uma capability do `ai-exec`; só o `ai-router`, que não tem modelo de linguagem, tem uma, para entregar pedidos. O `ai-exec` chama o planejador (`planejar`) e o leitor (`extrair`) como servidores, e o retorno deles é dado, nunca chamada. Assim, um planejador tomado só consegue devolver um plano ruim, que passa pela checagem de tipos e pela política.

   ```
   cockpit → ai-router → ai-exec ─┬→ ai-planner ─→ oie, ai-memory (leitura)
                                  ├→ ai-reader ──→ oie
                                  ├→ policyd ────→ displayd (Faixa)
                                  ├→ ferramentas (optfs, statd, fetchd, ai-memory)
                                  ├→ auditd
                                  └→ cockpit (Hud@1)
   ```

   Isto difere de uma frase do SDD 12.1 ("`ai-router` envia ao `ai-exec` e ao `ai-planner`"): o roteador entrega tudo ao `ai-exec`, dizendo se o pedido já tem plano ou se precisa planejar.
2. **Processos do M8 e o que cada um recebe:**

   | Processo | Pasta | Recebe | Não recebe |
   |---|---|---|---|
   | `ai-router` | `ai/router` | `optimus.ai.Exec@1` | `oie`, rede, arquivos |
   | `ai-planner` | `ai/planner` | `optimus.ai.Infer@1`, `optimus.ai.Recall@1` (leitura da memória) | qualquer ferramenta, rede, arquivos |
   | `ai-reader` | `ai/reader` | `optimus.ai.Infer@1` | memória, ferramentas, rede, arquivos |
   | `ai-exec` | `ai/exec` | ferramentas, `Policy@1`, `Audit@1`, `Hud@1` | `oie`, `Trusted@1`, `NetAccess`, `Directory@1` |
   | `ai-memory` | `ai/memory` | pasta `/data/ai`, `optimus.ai.Embed@1` | rede, ferramentas |
   | `oie` | `ai/oie` | pesos já carregados (só leitura) | todo o resto |
   | `modeld` | `services/modeld` | partição de modelos (leitura) | rede, `data` |
   | `policyd`, `auditd`, `optfs`, `statd`, `fetchd` | `services/` | ADRs 0083, 0086, 0089 e 0090 | |

   O `ai-exec` não ter `NetAccess` aperta a ADR 0068, item 7, que o previa: quem fala com a rede é o `fetchd` (ADR 0090), e o `ai-exec` só chama a ferramenta dele.
3. **Entrada do usuário.** `optimus.ai.Chat@1` é servida pelo `ai-router` só ao `cockpit` (nome conferido no `svcmgr`). O que chega por ela leva a origem `USER`. O `cockpit` não é TCB: um `cockpit` tomado pode inventar um pedido, e por isso nenhuma ação R3 depende só da origem `USER` (ADR 0086). O envio de formulário da HUD Spec (ADR 0077, item 8) entra pela mesma interface, com o `id` da spec e os valores tipados.
4. **Roteador.** Primeiro uma gramática fixa de comandos em pt-BR e en-US (`data/router/`), que já devolve um plano OPS pronto. Se nada casa, um classificador linear sobre n-gramas de caracteres, em inteiros e de até 1 MiB, escolhe entre `conversa` e `planejar`. Sem modelo de linguagem e em menos de 20 ms. Na dúvida, `planejar`.
5. **Resposta do planejador.** Ele devolve exatamente uma de duas formas, garantidas pela gramática (ADR 0084): um texto de resposta ou um plano OPS (ADR 0085). O texto chega ao `cockpit` em fluxo, conforme é gerado.
6. **Ciclo com limites.** Um pedido tem no máximo 1 plano e 3 replanejamentos (SDD 12.2), 512 passos executados e um prazo por perfil (padrão 120 s, fora o tempo de espera do usuário). Um pedido por vez por usuário; o seguinte espera na fila, de até 8. `cancelar` vale a qualquer momento e interrompe a geração no próximo token.
7. **Honestidade.** Todo passo que falha aparece no cartão da Tarefa com o motivo dado pela ferramenta, não pelo modelo. O planejador recebe a falha como dado e não pode marcar o pedido como concluído: quem diz "concluído" é o `ai-exec`, pelo resultado dos passos. O grau de confiança que o SDD 12.7 pede aparece como autoavaliação do modelo (`alta`, `média`, `baixa`), com esse nome.
8. **Sem IA o sistema segue de pé.** Se o `oie` ou o modelo faltam, os comandos do roteador continuam, e a Conversa diz que o modelo não está disponível. Todos os processos de IA reiniciam pelo `svcmgr`; um pedido em curso na queda termina como falho, nunca é repetido sozinho (um passo com efeito poderia rodar duas vezes).
9. **Prioridades** (SDD 6.6): `ai-exec` 130, `policyd` e `auditd` 140; `ai-router`, `ai-planner`, `ai-reader` e `oie` em primeiro plano 100, abaixo do `cockpit` e do `displayd` (125); indexação da memória 40.
10. **Fora do M8**, com o marco que recebe:

    | O quê | Marco |
    |---|---|
    | voz (`voiced`, `audiod`) | M9 |
    | assinatura ML-DSA-65, Secure Boot, TPM, login, atualização A/B (inclui a ADR 0057, T-530) | M10 |
    | ferramentas Wasm e execução de código em sandbox | M11 |
    | GPU, AMX, medição em hardware real | M12 |
    | `evolved`, `ctxd`, persona configurável, biblioteca de habilidades | M13 |
    | nuvem opcional (SDD 12.14) | sem marco no SDD; ADR própria |
    | vários planos candidatos e verificador (perfis JARVIS e Premium) | depois da GPU |

## Alternativas consideradas

- **Planejador chama o `ai-exec`:** segue a letra do 12.1, mas dá a um processo com modelo um caminho para pedir ação fora de um pedido do usuário. Rejeitada.
- **Um processo só com planejador, leitor e executor:** menos IPC e menos memória, mas desfaz a ADR 0019. Rejeitada.
- **Roteador com modelo pequeno (até 10 MiB, SDD 12.13):** acerta mais frases livres, mas não cabe em 20 ms na CPU do Lite sem mais trabalho. Volta se a avaliação (ADR 0088) mostrar que o classificador linear erra demais.
- **Começar pela conversa, sem política nem ferramentas:** daria resultado visível antes, mas criaria um caminho sem `policyd` que depois teria de ser desfeito. A ordem do backlog entrega a conversa cedo, já passando pelo `ai-exec`.

## Consequências

- O M8 cria doze processos novos. A cota e o heap de hoje não comportam isso; a ADR 0082 resolve antes.
- O modelo de ameaças ganha as fronteiras novas; as lacunas 2, 5 e 6 da seção 10 dele fecham nas ADRs 0084 e 0086.
- O M8 não fecha gate: o Gate 3 vem depois do M11 (SDD 19).
- Qualquer mudança no que está acima exige ADR nova.

## Decisões aprovadas

1. O `ai-exec` conduz; planejador e leitor só respondem.
2. O `ai-exec` fica sem `NetAccess` e sem acesso direto à Faixa.
3. Roteador por gramática e classificador linear, sem modelo de linguagem.
4. A lista do que fica fora do M8.

## Notas de implementação (T-841, planejador, 2026-12-25)

- **Item 5:** o texto de resposta sai em registros `TEXTO` e o plano em registros `PLANO` (`lib/oai`), para o `ai-exec` repassar a resposta em fluxo sem mostrar um plano por engano.
- O `ai-planner` larga o pedido de um `ai-exec` que morreu quando o novo anexa o anel, como o `ai-reader` já faz.

## Notas de implementação (T-841, execução, 2026-12-25)

- **Item 6:** só a falha de um passo, o plano inválido e o limite de um plano voltam ao planejador. Negativa da política, falta de resposta do usuário (10 minutos), prazo e dúvida sobre um passo com efeito encerram o pedido.
- **Item 8:** um passo com efeito cuja resposta se perdeu, ou veio fora do contrato, não é repetido nem replanejado: o cartão diz que não se sabe se aconteceu.
- Um plano pronto do roteador que falha não é replanejado, porque não há modelo que o tenha escrito.
- A resposta de um `ask_user` volta por `Exec.formulario` com o `id` `<spec>/<painel>` e os valores em JSON. Ela não é um pedido novo e não tem `FIM`.

## Notas de implementação (T-841, serviço, 2026-12-25)

- **Item 3:** o `ai-exec` tem duas threads. Uma atende o `Exec@1` e só guarda pedidos, cancelamentos e respostas; a outra conduz. Assim o roteador e o `cockpit` nunca esperam por um passo, e o `cockpit` pode mostrar um cartão enquanto manda um pedido.
- **Item 6:** o pedido em curso não conta na fila de 8. Um pedido cancelado na fila tem o `FIM` na vez dele. O cancelamento interrompe a geração e as esperas; uma ferramenta já chamada termina antes, em até 20 segundos.
- **Item 8:** o `ai-exec` que reinicia mostra um cartão com o aviso, sem dizer qual pedido parou, porque o estado morreu com ele. O pedido não ganha um `FIM`: o `cockpit` nota a queda pelo cartão ou pelo `Unavailable` da próxima chamada (T-846).
- O endpoint de uma ferramenta é pedido ao `svcmgr` a cada chamada. Com um guardado, o erro de um serviço que reiniciou antes da chamada pareceria um passo de resultado incerto.
- O texto deixa 1 KiB livre no anel do `cockpit` para os `FIM`: um `cockpit` que parou de ler perde texto, não o fim do pedido.
- Um `cockpit` novo não recebe os registros de um pedido feito pelo anterior.
- O `ai-exec` está só no cenário de teste (`cargo xtask test ai`). A entrada na imagem de sempre espera o `oie` (T-827) e o `cockpit` (T-846), com a cota de 8 MiB.

## Notas de implementação (T-846, Conversa, 2026-12-26)

- **Item 3:** o `cockpit` pede `svc:optimus.ai.Chat@1?` e liga só quando há o que mandar. O `ai-router` e o `ai-exec` entram na imagem de sempre; o `ai-planner` e o `ai-reader` ainda não entram, porque a cota deles não cabe no heap de 176 MiB, mesmo com o `oie` (T-827) já na imagem. Até lá só os comandos da gramática respondem, e a Conversa diz que o modelo não está disponível.
- **Na imagem de sempre (T-888, 2026-12-26):** o `ai-planner`, o `ai-reader`, o `ai-memory` e o `fetchd` entram, depois do ajuste das cotas e da ADR 0096. O `ai-exec` passa a pedir `Web@1?` e `Memory@1?`. Sem modelo no disco, o usuário lê que o modelo não está disponível assim que o `modeld` desiste do disco (20 s).
- **Item 6:** com um pedido em curso, Esc na Conversa ou na Tarefa o cancela. Se o `FIM` não vier, um segundo Esc larga o pedido, e o `cockpit` troca o anel para o resto dele não aparecer no seguinte.
- **Item 8:** o cartão `ai-exec` ("Assistente reiniciado") encerra o pedido em curso na Conversa.
- O `cockpit` só envia ao roteador a resposta de um `ask_user` (spec `pergunta-*`): o `ai-exec` recusaria qualquer outro formulário.

## Notas de implementação (T-912, plano completado, 2026-12-30)

- **Item 5:** o `ai-planner` completa o plano aceito que termina numa leitura (`files.list`, `files.search`, `files.read`, `memory.list`, `memory.search`, `calc.eval`, `status.get`, `web.fetch`) com o `ui.show` do resultado; no `web.fetch`, lê antes o arquivo que a busca gravou. O modelo pequeno costuma esquecer esse passo, e o usuário lia só "Concluído". Só entram leituras e o `ui.show`, e o plano completado passa pelo `ai-exec` e pela política como qualquer outro. Um plano pronto do roteador não passa por isto.
