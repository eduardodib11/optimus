# ADR 0051: Falta de DMA contida e driver reiniciado

- Status: aceita; revisada e aprovada pelo Eduardo em 2026-11-16 (T-508)
- Data: 2026-11-13
- Origem: SDD v1.0, seção 8.1 (driver isolado; falha contida e reiniciada); backlog do M4, T-422
- Relaciona-se com: ADR 0035 (item 6, `obj_bind_notify`), 0042 (itens 4 e 5), 0044 (item 4), 0050

## Contexto

A ADR 0044 (item 4) manda a falta de IOMMU virar registro no log e "um evento ao `devmgr`, que reinicia o driver (T-422)". Hoje o kernel só registra a falta (`okernel: falta de DMA: dev=… iova=… motivo=…`): o driver que a causou segue vivo e com o domínio. Falta dizer como o evento chega ao `devmgr`, o que significa conter, e como o driver volta, sem acrescentar syscall (a ABI v1 fica em 34).

## Decisão

1. **Evento por notificação.** `obj_bind_notify` passa a aceitar um `DmaDomain` (direito `BIND`, que o `devmgr` já tem nas originais, ADR 0044 item 3): o domínio sinaliza `bits` na `Notification` ligada a cada falta de DMA atribuída a um dos dispositivos dele. O kernel descobre o domínio pelo BDF da falta (a tabela `ATTACHED`) no tratador da interrupção de falta (VT-d) ou na leitura do log de eventos (AMD-Vi). O detalhe da falta continua só no log. Sem ligação, nada muda.
2. **Um bit por driver.** O `devmgr` liga todas as notificações dos domínios que criou a uma só, com um bit por driver ligado (até 64; o `devmgr` já limita os ligados). Acordado, ele lê os bits e trata cada driver que faltou.
3. **Contenção.** Para cada driver que faltou, o `devmgr`: (a) pede ao `svcmgr` que pare o driver (`driver_stop(id)`, método novo, só do `devmgr`, só para driver em `Running`: destrói a thread do driver como o desligamento ordenado faz, sem a política de reinício do serviço); (b) revoga e destrói as originais dos recursos, o que destrói o domínio e o desliga do BDF (ADR 0042, item 5): sem domínio, a IOMMU barra todo DMA do dispositivo até a nova partida.
4. **Reinício.** Depois da contenção o `devmgr` repete a partida do item 4 da ADR 0042 (recursos novos, `driver_give` e `driver_start`), com recuo e teto: no máximo 3 faltas do mesmo driver em 60 s; passado disso, o driver fica parado e o `devmgr` registra `devmgr: driver <nome> isolado após N faltas`. O sistema e os outros drivers seguem.
5. **Geração.** O `devmgr` carimba o `badge` da cópia do `dma` entregue ao driver com o número da partida (0, 1, …), para um driver de teste saber se é a primeira vez.
6. **Sem segunda thread.** O `devmgr` continua com uma linha de execução (`max_threads` = 1): o laço do `DeviceBus` espera o endpoint com prazo de 50 ms e, a cada volta (por prazo ou por pedido atendido), lê a notificação de faltas sem bloquear. A contenção começa em até 50 ms da falta.
7. **Sem IOMMU** (ADR 0044, item 5) não há falta nem evento: a marca "isolamento de DMA ausente" continua valendo.
8. **Aceite (T-422).** `cargo xtask test iommu`: o `drvteste` na primeira partida faz o DMA fora do domínio e fica em laço; o `devmgr` o contém e o reinicia; na segunda partida ele faz o DMA válido e termina bem, o `okernel` registra a falta e o boot segue até o desligamento ordenado. Os testes de unidade cobrem o encaminhamento da falta ao domínio.

## Alternativas consideradas

- **O kernel mata o driver:** rejeitado, política de reinício fica em usuário (ADR 0001 e 0013).
- **Syscall nova para consultar faltas:** rejeitado, a ABI v1 está congelada em 34; `obj_bind_notify` já é o canal de eventos de objetos (ADR 0035).
- **Deixar o `svcmgr` reiniciar o driver sozinho:** rejeitado, os recursos do dispositivo são do `devmgr`, e só um novo `driver_start` com recursos novos o parte de novo.

## Consequências

- A T-422 sai em PRs pequenos: kernel (ligação e despacho), `svcmgr` (`driver_stop`, versão menor 1.3 do `Supervisor`), `devmgr` (contenção e reinício) e o cenário de teste.
- Qualquer mudança no que está acima exige ADR nova.

## Notas de implementação (T-750, 2026-12-23)

Nada acima muda; é o lado que faltava do item 4 da ADR 0043 (o `devmgr` liga o bus master só com o domínio já ligado ao BDF).

- **O `devmgr` desliga o bus master antes de o domínio morrer.** No desligamento o `svcmgr` mata os drivers sem que eles resetem os dispositivos, e o domínio morre quando o `devmgr` sai. Um dispositivo ainda ligado (o `virtio-console` com um cliente conectado, o `virtio-net` com um quadro chegando) consultava a fila sem domínio, e a IOMMU registrava `falta de DMA` com motivo 0x2 (sem entrada de contexto). O DMA já era barrado; o defeito era o dispositivo largado em operação. Agora, ao perder o endpoint, o `devmgr` apaga o bus master de cada função que ligou, espera as transações pendentes (`PCIe`, com teto) e só então sai: `devmgr: DMA desligado em N dispositivos`.
- **Na contenção (item 3) e na partida que falha, o mesmo:** o dispositivo para antes de perder o domínio, e na nova partida não entra ligado no domínio novo.
- **Limite.** Se o próprio `devmgr` for morto à força (queda, ou mais de 500 ms para sair no desligamento), ninguém apaga o bus master. A IOMMU continua barrando o DMA, com a falta no log. (Resolvido para o `devmgr` reiniciado pela T-856, abaixo.)

## Notas de implementação (T-856, 2026-12-24)

Nada acima muda, e nenhum contrato novo.

- **O `devmgr` confere o bus master na partida**, antes do `ready`. Ele lê o ECAM inteiro, porque um `devmgr` reiniciado não recebe os nós de novo, e em cada função de ponta com o bus master ligado tenta ligar um `DmaDomain` de sonda ao BDF. O kernel recusa se a função já está num domínio vivo, e quem tem driver vivo está: o driver e o `svcmgr` seguram cópias do domínio. Se a ligação passa, ninguém é dono: o `devmgr` apaga o bus master e solta a sonda. Pontes e IOMMU ficam de fora. A conferência também apaga o que o firmware deixou ligado.
- **Na saída**, com os drivers já mortos, o `devmgr` apaga todo bus master, inclusive o de drivers partidos por uma instância anterior.
- **No `svcmgr`**, para o domínio morrer quando o dono some: os recursos dados e não partidos saem com a morte do `devmgr`; os de um driver que não volta (`never` ou `Failed`) saem na hora; no desligamento, as cópias dos drivers só saem depois do `devmgr`.
- **Limites.** Um driver que termina com o `devmgr` vivo deixa o bus master ligado até o `devmgr` sair ou reiniciar; sem o domínio, a IOMMU barra o DMA. Sem `devmgr` (cinco falhas em 1 min), ninguém apaga. O `devmgr` reiniciado não recebe os nós, então não contém faltas dos drivers da instância anterior.
