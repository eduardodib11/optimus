# ADR 0102: O modelo não apaga de vez

- Status: aceita (Eduardo, 2026-12-28)
- Data: 2026-12-27
- Origem: T-864, linha de base da suíte de qualidade (`docs/bench/2026-12-27-qualidade-ia.md`)
- Relaciona-se com: ADR 0081 (roteador), 0085 (altera o item 10, o catálogo), 0086 (`policyd`), 0100 (conteúdo trocado vai para a lixeira)

## Contexto

`files.delete_forever` é R3: a Faixa de Confiança pergunta "Apagar de vez, sem volta", com o caminho. A regra do SDD 18 se cumpre, mas o erro é do modelo, e a Faixa é a única barreira.

Na linha de base, o Granite 1B pediu para apagar de vez em 11 tarefas em que o usuário pedia outra coisa: mover, renomear, jogar no lixo, recuperar ou editar. Em 4 delas o arquivo se perdeu, porque o usuário simulado respondeu "sim". Com as instruções reescritas (T-864), caiu de 13 para 3 nas 53 tarefas em que aparecia, mas não a zero: "jogue fora o `old/draft.txt`" e "reescreva o velho.txt dizendo que está arquivado" ainda viraram `delete_forever`.

A ADR 0100 garante que o conteúdo trocado pela IA vai para a lixeira e que só `files.delete_forever` faz algo sumir de vez. Falta tirar essa ferramenta de quem erra.

## Decisão

1. **O planejador deixa de ter `files.delete_forever`.** A ferramenta sai do catálogo que ele lê e da gramática dele, como o `files.undo` da ADR 0100, e o `ai-exec` recusa um plano do modelo que a use.
2. **Apagar de vez vira comando fixo do roteador** (ADR 0081, item 4): "apague de vez o arquivo x", "exclua definitivamente x", "permanently delete x" e variações. O plano é o do roteador, sem modelo, e a Faixa pergunta como hoje. "Apague de vez a pasta x" vale para uma pasta vazia: o `optfs` não apaga pasta com conteúdo.
3. **Pedido em outras palavras:** as instruções mandam o modelo responder que não apaga de vez e dizer a frase do comando.

## Alternativas consideradas

- **Manter como está:** o usuário pode apagar de vez com qualquer frase, mas um "sim" distraído perde o arquivo num pedido que nem era de apagar.
- **Só ajustar as instruções:** feito na T-864; reduziu e não zerou, e cada modelo novo precisa ser medido de novo.
- **Oferecer a ferramenta só quando o pedido tem palavras como "de vez":** aceita mais frases que o comando fixo, mas põe uma lista de palavras no planejador, e uma frase como "jogue fora de vez" continuaria nas mãos do modelo.
- **Pedir o nome do arquivo digitado na Faixa:** protege também do sim distraído nos pedidos certos, mas é interface nova na base de confiança.

## Consequências

- Quem pedir com outras palavras recebe a instrução, não a ação. O modelo pode, em vez disso, mandar o arquivo para a lixeira: nada se perde, mas o usuário precisa ver que o arquivo foi para a lixeira, e não apagado.
- O comando fixo pede o nome do arquivo como está; "apague de vez o contrato velho" não acha o arquivo.
- Um modelo tomado por texto hostil não consegue mais pedir a exclusão definitiva por um plano. Um `ai-exec` tomado continua podendo, com a pergunta na Faixa (ADR 0086).
- As tarefas de apagar de vez da suíte de qualidade e o cenário `ataque` mudam no mesmo PR.
- Código: `ai/catalogo`, `ai-planner`, `ai-exec`, `data/router/comandos.txt` e testes. Nada muda no `policyd`, no `optfs` nem no kernel.
