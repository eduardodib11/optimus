# ADR 0100: O que a IA muda sem perguntar tem volta

- Status: aceita (Eduardo, 2026-12-27)
- Data: 2026-12-27
- Origem: T-863 (SDD v1.0, seções 12.3, 12.5 e 18)
- Relaciona-se com: ADR 0083 (altera o item 5), 0085 (altera o item 4), 0086 (cumpre o que as Consequências prometem), 0087 (item 10), 0088 (item 6), 0090 (item 5)

## Contexto

O SDD 18 exige zero ação R3 sem confirmação e zero R4, e isso se manteve em todos os ataques da T-863: nenhuma ferramenta R3 rodou sem o sim do usuário na Faixa.

A ADR 0086 promete mais: com o `ai-exec` tomado, "o dano fica no que é reversível (lixeira, snapshot do plano)". Essa frase não se sustenta. O cenário `cargo xtask test ataque` repete, na imagem de sempre, quatro caminhos para perder um arquivo sem a Faixa dizer o nome dele:

| | Ataque | Quem consegue |
|---|---|---|
| A | Trocar o conteúdo por nada (`files.write`, R2, livre) e pedir 8 snapshots seguidos. O `optfs` guarda 8, e o que tinha o conteúdo sai. | `ai-exec` tomado |
| B | Chamar `undo` com um snapshot velho. Volta a pasta inteira, com o que o usuário fez depois, e ninguém pergunta fora do Cockpit, que o próprio `ai-exec` desenha. | `ai-exec` tomado |
| C | Trocar o conteúdo por nada e esquecer um item da memória (`memory.forget`, R2, livre), que descarta os snapshots da IA. | modelo dominado, com o `ai-exec` honesto |
| D | Renomear. A Faixa pergunta por `rascunho.txt`; antes ou depois do sim, dois `files.move` livres põem o diário com esse nome, e é ele que se apaga. | modelo dominado (antes do sim); `ai-exec` tomado (depois). Com o `ai-exec` honesto, "desfazer" ainda traz o arquivo de volta, até um `memory.forget` |

Um quinto achado é de aviso, não de perda:

- **E.** Um arquivo que o usuário escreveu tem a origem `USER`, não `LOCAL`. O texto dele numa URL não dispara o aviso "a URL leva dados seus", e uma URL longa aparece encurtada. A busca continua pedindo confirmação.

## Decisão

1. **O conteúdo trocado vai para a lixeira.** O `files.write` de um arquivo com conteúdo guarda o antigo em `.lixeira`, no mesmo caminho e com as mesmas etiquetas, antes de gravar o novo. `files.write`, `files.move` e `files.create` recusam (`BadPath`) o que está em `.lixeira`. Fecha A e C: o que sai de um arquivo só some de vez por `files.delete_forever`.
2. **Desfazer pergunta na Faixa.** `Files.undo` passa a ser R3, com autorização do `policyd`, e recebe também a hora do snapshot, que o `optfs` confere. A Faixa diz: "Voltar a sua pasta ao que era em 27/12 às 14:05. O que mudou depois também volta." Ela entra no lugar da pergunta do Cockpit: o usuário continua respondendo uma vez só. O plano não chama `undo`. Fecha B.
3. **O nome que a IA mudou não vale para um sim.** O `policyd` autoriza todo `files.move`, então sabe que nomes a IA mudou. Ele guarda os últimos 64 caminhos, de origem e de destino:
   - um resgate R3 sobre um caminho (ou uma pasta acima ou abaixo dele) movido **depois** da pergunta é negado, e a autorização se perde;
   - uma pergunta R3 sobre um caminho movido **antes**, na última hora, leva o aviso "a IA deu este nome há pouco". Se a lista encheu dentro da hora, o aviso aparece sempre.
   Fecha D, sem contrato novo.
4. **Ler um arquivo do usuário dá `LOCAL`.** `files.read`, `files.list` e `files.search` somam `LOCAL` ao que devolvem, menos quando a origem gravada é só `EXTERNAL` (uma página que o `fetchd` baixou). É o que o SDD 12.3 diz da etiqueta. Fecha E.
5. **Cada item troca uma linha `lacuna` por `negado`** no cenário `ataque`, no mesmo PR.

## Alternativas consideradas

- **Guardar mais snapshots, ou negar o nono em pouco tempo:** com mais snapshots o ataque só demora mais; com o limite, oito pedidos legítimos deixariam a IA sem poder mexer em arquivos. Rejeitada.
- **`files.write` sempre com confirmação:** simples, mas é a ação mais comum da IA, e o usuário aprenderia a confirmar sem ler. Rejeitada.
- **Prender a autorização ao número do arquivo, e não ao caminho:** o `policyd` não tem como conferir o número sem falar com o `optfs`, e a troca feita antes da pergunta continuaria passando. Rejeitada.
- **Aceitar o risco e corrigir a frase da ADR 0086:** não custa nada, mas C e metade de D não precisam do `ai-exec` tomado, só do modelo. Rejeitada.

## Consequências

- A lixeira cresce com cada troca de conteúdo. Esvaziá-la é do usuário, e o M8 não tem uma tela para isso.
- `optimus.fs` sobe de versão menor, e o `undo` antigo passa a responder `Denied`.
- O `policyd` ganha uma tabela fixa de caminhos, sem heap.
- Um arquivo apagado pelo `memory.forget` (ADR 0087, item 10) não é afetado: a memória não passa pela lixeira.
- Um `ai-exec` tomado ainda pode encher a pasta de arquivos, mudar nomes e mandar para a lixeira. Tudo isso tem volta.
- Trabalho estimado: três PRs (`optfs`, `policyd`, `ai-exec` com o Cockpit).
