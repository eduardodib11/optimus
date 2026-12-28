# ADR 0098: pausar a gravação e mudar o prazo da memória

- Status: aceita (aprovada pelo Eduardo em 2026-12-27)
- Data: 2026-12-26
- Origem: T-891, achado na T-848
- Relaciona-se com: ADR 0085 (catálogo de ferramentas), 0086 (`policyd`), 0087 (`ai-memory`)

## Contexto

A ADR 0087 (item 4) diz que as conversas são guardadas por 90 dias e que o usuário pode pausar a gravação ou mudar o prazo. A biblioteca `ai-memory` já faz as duas coisas e grava a escolha em `/data/ai`, mas nada as chama: o catálogo de ferramentas é fixo (ADR 0085) e não há outro caminho do usuário até a memória.

Dois fatos pesam na escolha. A política da ADR 0086 deixa um R2 sem confirmação quando nada é `EXTERNAL`, e quem escreve o plano é um modelo. E encurtar o prazo apaga conversas sem volta.

## Decisão

O usuário pede por conversa ("pare de gravar nossas conversas", "guarde só por 30 dias").

1. **Duas ferramentas novas**, R2, servidas pelo `ai-memory` (`optimus.memory` 1.1):

   | Ferramenta | Argumento | O que faz |
   |---|---|---|
   | `memory.recording` | `on: logico` | liga ou pausa a gravação das conversas |
   | `memory.retention` | `days: numero`, de 1 a 3650 | muda o prazo das conversas |

2. **Toda mudança pede o sim do usuário**, numa pergunta do `cockpit`, como o `memory.save`. A pergunta diz o que vale hoje, o que vai valer e quantas conversas o prazo novo apaga.
3. **Pausar** só impede conversas novas. O que já está guardado continua lá e continua vencendo no prazo. O perfil (`memory.save`) não muda.
4. **Encurtar o prazo apaga como o `memory.forget`:** regrava os segmentos e descarta os snapshots automáticos da IA. Com isso, as ações anteriores da IA em arquivos deixam de poder ser desfeitas, e a pergunta diz isso.
5. **O painel "o que você sabe sobre mim?"** passa a mostrar se a gravação está ligada e qual é o prazo, lidos do serviço por um método que não é ferramenta.

## Alternativas consideradas

- **Controles no painel do `cockpit`, fora do catálogo:** a IA não alcança a configuração, o que é mais forte contra um plano errado. Pede um caminho novo do `cockpit` até a memória e tela nova, num serviço que a T-846 está mudando, e não atende quem só fala com o sistema.
- **Adiar:** menos trabalho agora, mas a ADR 0087, já aceita, fica sem a pausa e o prazo que promete.
- **R3, com confirmação na Faixa:** fica dentro da base de confiança, mas põe um ajuste do próprio usuário na classe das ações mais perigosas, e o `memory.forget`, que também apaga, é R2.

## Consequências

- O catálogo do M8 (ADR 0085, item 10) ganha duas linhas, e o esquema do planejador cresce.
- A proteção contra um plano errado é a pergunta no `cockpit`, fora da base de confiança: a mesma do `memory.save`.
- O código é um PR depois do #400: `memory.oidl`, `ai-memory`, `ai-exec`, o resumo do `policyd`, o roteador e testes. Nada muda no `cockpit` nem no kernel.

A ADR 0103 (2026-12-28) alterou o item 2 para o prazo: `memory.retention` passou a R3, e a pergunta é da Faixa.

## Notas de implementação (T-891, 2026-12-27)

- O método que não é ferramenta é `Memory@1.1.settings(days)`: devolve se a gravação está ligada, o prazo de hoje e quantas conversas um prazo de `days` dias apagaria agora.
- `recording` e `retention` exigem a autorização do `policyd`, resgatada por `Redeem@1`, como o `forget`.
- A pergunta é do `ai-exec` e vem antes do pedido ao `policyd`. Pedir o que já vale não pergunta nada.
- Comandos sem modelo, em `data/router/comandos.txt`: pausar, voltar a gravar e "guarde as conversas por N dias".
