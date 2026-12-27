# ADR 0099: regras e listas do usuário em `/data/policy`

- Status: aceita (aprovada pelo Eduardo em 2026-12-27)
- Data: 2026-12-26
- Origem: T-883; pendência da T-835 e da T-816
- Relaciona-se com: ADR 0083 (pastas por capability), 0086 (itens 5 a 7), 0090 (item 5)

## Contexto

A ADR 0086, item 6, diz que as regras do usuário ficam em `/data/policy` e se somam às de fábrica. Ela não diz o nome dos arquivos, o formato das listas nem o que o `policyd` faz quando não consegue ler o que está lá. Hoje o `policyd` não lê nada: toda lista é "talvez" e toda `web.fetch` pede confirmação.

Ignorar um arquivo de regras com defeito afrouxaria a política: um `deny` do usuário deixaria de valer sem ninguém perceber.

## Decisão

1. **Acesso.** O `policyd` pede `fs:dir:/data/policy:ro`. Ele não grava na pasta.
2. **Regras:** um arquivo, `regras.opl`, com o texto da OPL v1 (`docs/spec/opl.md`), até 16 KiB. O `policyd` compila o texto na própria máquina.
3. **Listas:** um arquivo, `listas`, em UTF-8, até 16 KiB. Cada linha é `nome item` (`known_domains docs.rust-lang.org`). Linha vazia ou começada por `//` é ignorada. O nome segue a regra de nomes da OPL.
4. **Quando lê.** A cada `authorize`, antes de decidir, com prazo curto. Uma mudança vale no pedido seguinte.
5. **Arquivo que não existe** é regra nenhuma e lista vazia.
6. **Regras que não carregam** (volume trancado, `optfs` fora do ar, leitura com erro, texto grande demais ou inválido): **todo passo R2 e R3 é negado** até elas voltarem a carregar. R0 e R1 seguem, como já acontece sem o `auditd` (ADR 0086, item 10). O motivo vai para a serial, com a linha do erro.
7. **Listas que não carregam** ou com linha inválida valem "talvez", como a OPL já manda: a regra que as consulta se aplica.

## Alternativas consideradas

- **Negar também R0 e R1 quando as regras não carregam:** nada escapa, mas um erro de digitação para a IA inteira.
- **Pedir confirmação física em vez de negar:** o sistema continua útil, mas o usuário pode confirmar uma ação que a regra dele proibia.
- **Ignorar o arquivo com defeito:** afrouxa em silêncio.
- **Guardar as regras já compiladas em binário:** dispensa o compilador no `policyd`, mas o usuário não conseguiria ler nem editar o arquivo.
- **Uma lista por arquivo:** mais arquivos para ler e conferir, sem ganho.

## Consequências

- Com o item 6, um `deny` do usuário sobre uma ferramenta R0 ou R1 não vale enquanto as regras estiverem com defeito.
- O `policyd` passa a partir depois do `optfs`. Sem o `optfs` ele não sobe, e toda ação da IA é negada.
- O compilador da OPL entra em execução na TCB. Ele passa a escrever num buffer fixo, sem heap, para a cota do `policyd` não crescer 2 MiB.
- Ninguém grava na pasta ainda. A gravação (regra proposta pela IA, ADR 0086, item 6, e o domínio que entra na lista depois da confirmação, ADR 0090, item 5) é tarefa à parte, com confirmação física.
- Os contadores de taxa (`rate`) continuam "talvez": a regra que os usa sempre se aplica.

## Notas de implementação (T-883)

- Quem vier a gravar em `/data/policy` tem de trocar cada arquivo de uma vez. O `policyd` lê em vários pedidos, e um arquivo pela metade, ou vazio entre o `truncate` e o `write`, é uma política válida e mais fraca. O `Directory` ainda não troca um arquivo por outro (`rename` não sobrescreve).
- Um aviso (`warn`) longo demais para a Faixa nega o passo, como qualquer resumo que não cabe (ADR 0086, item 7).
