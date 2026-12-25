# ADR 0094: Teto de níveis de SPLIT na cota comum

- Status: aceita (aceita pelo coordenador em 2026-12-25, por delegação do Eduardo)
- Data: 2026-12-25
- Origem: T-857, revisão do PR #340 (SDD v1.0, seções 6.1 e 6.2)
- Relaciona-se com: ADR 0006 (`MemoryQuota`), 0009 (pontos de preempção), 0043 (cota de dispositivo), 0082 (`MAX_PAGES_SPLITS`)

## Contexto

A cota filha mantém a mãe viva, e apagar a última capability de uma cadeia solta todas as mães. O PR #340 tirou a recursão que estourava a pilha do kernel, mas a soltura continua num trecho só, sem ponto de preempção e com a trava da árvore de capabilities (`CDT`) na mão.

Cada elo custa 56 bytes. Com 12 MiB, o maior `mem:quota` dos manifestos de hoje, cabem uns 220 mil. Medido sob TCG, cada elo leva 0,56 µs em release e 14,7 µs em depuração; em KVM não foi medido. A ADR 0009 pede fatias de até 50 µs.

## Decisão

1. **A cota comum tem no máximo 8 níveis de `SPLIT`** (`MAX_SPLITS`) abaixo da cota raiz. Além disso `obj_create` dá `InvalidArgument` e não cobra nada, como já faz a cota de páginas grandes (ADR 0082, teto de 4).
2. **A cota de dispositivo ocupa um nível**, porque é filha da raiz, e as filhas dela contam a partir daí.
3. **A soltura continua em laço.** A pilha que ela gasta não depende do teto.

## Alternativas consideradas

- **Soltar em fatias, com uma lista adiada:** mantém o `SPLIT` sem limite, mas pede estado global, drenagem em todo caminho que solta objetos e uma cota que volta depois de a syscall terminar. Rejeitada.
- **Manter só o laço:** deixa um serviço parar a CPU por um tempo que cresce com a cota dele, contra a ADR 0009. Rejeitada.

## Consequências

- Muda o comportamento de `obj_create` acima de 8 níveis. A imagem usa 2: do `root` para o `svcmgr` e do `svcmgr` para o serviço.
- Um serviço que queira repartir a própria cota em mais de uns 5 níveis, como uma sandbox dentro de outra, não consegue. Subir o número depois é compatível; baixar, não.
- Vale só para cadeias de cotas. Um `CapSpace` guardado em outro também é solto de uma vez, com recursão; isso fica para a T-858.
