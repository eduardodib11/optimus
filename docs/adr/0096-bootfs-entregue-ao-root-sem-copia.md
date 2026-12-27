# ADR 0096: Bootfs entregue ao `root` sem segunda cópia

- Status: aceita (aprovada pelo Eduardo em 2026-12-26)
- Data: 2026-12-26
- Origem: T-888 (SDD v1.0, seções 5.3, 6.4 e 7.2)
- Relaciona-se com: ADR 0006 (`MemoryQuota`), 0029 (altera o item 4 da decisão), 0082 (cota comum e reserva)

## Contexto

Os serviços da IA do M8 pedem uns 28 MiB de cota comum, e a máquina de referência do Lite tem 512 MiB. A T-888 mediu (TCG, tela de 1920x1080) quem é o limite:

| Medida | Valor |
|---|---|
| RAM reservada para `modeld` (228 MiB) e `oie` (62 MiB) | 290 de 296 MiB |
| RAM fora da reserva | uns 195 MiB |
| Heap do kernel no pico, com todos os serviços do M8 | 7,9 de 176 MiB |
| Soma dos `mem:quota` com todos os serviços do M8 | 148,4 de 149 MiB |

Os ajustes de cota da T-888 abriram lugar para todos os serviços já pedidos, com 0,6 MiB de sobra. O índice HNSW da T-849 pede mais 2 MiB (estimativa) e não cabe. Subir o limite do heap não ajuda: cada MiB a mais sai da reserva dos modelos, que está no fim.

O bootfs está duas vezes na RAM. O `optboot` o carrega numa faixa `MemKind::Bootfs`, que nunca vai para o alocador de páginas, e o kernel o copia para um `MemoryObject` cobrado da cota raiz (ADR 0029, item 4). A cópia mede 10,7 MiB na imagem de hoje, 12,1 MiB com os outros serviços do M8 já escritos, e cresce a cada serviço, que assim paga a cota própria e mais o tamanho do binário. O `svcmgr` precisa do bootfs enquanto a máquina roda, para reiniciar serviços, então nenhuma das duas some sozinha.

## Decisão

1. **O `root` recebe a imagem original.** O kernel cria um `MemoryObject` sobre os frames da faixa `MemKind::Bootfs`, em vez de copiá-los. A capability continua só com `READ | MAP`, e a entrega ao `root` não muda.
2. **O objeto não é dono dos frames.** Quando ele morre, os frames não vão para o alocador de páginas. Ele cobra da cota raiz só o próprio tamanho no heap, que é fixo.
3. **Mapeamento comum.** Páginas de 4 KiB, com cache e sem `EXEC`. Escrita, `mem_op` e entrada em `DmaDomain` são recusadas, seja qual for a capability.
4. **Só o kernel cria esse objeto, e só no boot.** Nenhuma syscall aceita endereço físico de RAM. A faixa é conferida contra o mapa de memória, como hoje, e o resto da última página é zerado antes do primeiro mapeamento, porque pode guardar dados do firmware.
5. **O espaço aberto vai para a cota do `svcmgr`.** `SVCMGR_QUOTA` sobe pelo que a implementação medir, e o heap do kernel fica em 176 MiB.

## Alternativas consideradas

- **Cota comum com dois contadores** (alternativa registrada na ADR 0082): separa os bytes do kernel dos frames de usuário. Muda a cobrança de todos os objetos e não abre quase nada aqui, porque o que falta é RAM fora da reserva, não heap. Continua registrada para máquinas com mais RAM.
- **Devolver a faixa original depois de copiar:** devolve a RAM, mas a cópia continua na cota raiz, que é onde os serviços não cabem. Rejeitada.
- **Subir o heap do kernel:** tira da reserva, e o modelo do Lite deixa de caber. Rejeitada.
- **Cotas por perfil de máquina:** dá mais espaço a quem tem mais RAM, mas não resolve o Lite, e a imagem passa a ter somas diferentes para conferir. Adiada.
- **Ficar só com os ajustes da T-888:** funciona até o próximo serviço ou aumento de binário. Rejeitada.

## Consequências

- Uns 12 MiB a mais, tanto na cota raiz quanto na RAM livre do Lite. Cabe a T-849.
- Um binário maior no bootfs deixa de tirar cota dos serviços.
- O teto do bootfs (`BOOTFS_MAX`, 16 MiB no xtask) passa a depender da RAM da máquina de 80 MiB do cenário de pressão, não mais da cota raiz.
- É código crítico do kernel: Opus/high, com testes de que o conteúdo é o mesmo, a escrita é recusada, a morte do objeto não devolve os frames e a sobra da última página vem zerada.
- A frase "o kernel copia a imagem do bootfs" da ADR 0029 deixa de valer.
