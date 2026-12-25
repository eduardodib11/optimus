# ADR 0089: Estado do sistema: página de contadores do kernel e `statd`

- Status: aceita (aprovada pelo Eduardo em 2026-12-24)
- Data: 2026-12-24
- Origem: backlog do M8, T-809; `docs/aceite/m7.md`, "O que segue em aberto" (SDD v1.0, seções 11.3, 12.5 e 14)
- Relaciona-se com: ADR 0036 (anel do log do kernel), 0038 (item 5, linhas de pressão), 0051 (faltas de DMA), 0077 (itens 6 e 7, `fluxo`), 0085

## Contexto

O Repouso mostra anéis de CPU, RAM, rede e segurança, mas o kernel não publica carga de CPU, e o único dado ao vivo, a memória em uso, vem de um serviço de teste. A ferramenta `status.get` ("como está o computador?") precisa dos mesmos números.

O kernel tem 34 syscalls estáveis (SDD 14). `sys_info` já devolve memória e CPUs a qualquer processo. Publicar por ela o tempo ocioso de cada CPU daria a qualquer processo um medidor fino da atividade dos outros.

## Decisão

1. **Página de contadores.** O kernel mantém um `MemoryObject` de uma página, só leitura para o usuário, com um registro por CPU: tempo ocioso acumulado, tempo ligado e trocas de contexto. Só a própria CPU escreve o registro dela, ao entrar e sair do ocioso, com um contador de sequência para a leitura não pegar um valor pela metade. Não há syscall nova nem custo no caminho rápido do IPC.
2. **Entrega por capability.** O `root` a recebe na tabela de partida e o `svcmgr` a entrega a quem pede `kernel:stats` no manifesto. No M8, só o `statd`.
3. **`statd`** junta as fontes e é o único provedor de estado: CPU (a página), memória (`sys_info` e as linhas de pressão), rede (`Config@1` do `netd`), disco (espaço livre do `optfs`), segurança (isolamento de DMA, faltas de DMA e DNS em claro) e serviços (os que reiniciaram, pelo `svcmgr`).
4. **O que ele serve:** `optimus.sys.Status@1`, com a ferramenta `status.get` (R0, origem `SYSTEM`), e o `fluxo` `Feed@1` da ADR 0077, que o `cockpit` lê a cada segundo no Repouso.
5. **Resolução de propósito grossa.** O `statd` publica médias de 1 s em passos de 1 %. O detalhe fino fica com ele, para o estado do sistema não virar canal lateral.
6. **O que não entra:** temperatura, frequência e energia (`powerd`, sem marco) e uso de CPU por processo, que pediria contabilidade no escalonador.

## Alternativas consideradas

- **Classe nova em `sys_info`:** menos código, mas sem controle de quem lê. Rejeitada.
- **Estimar a carga no `statd` com uma thread de prioridade 1:** não mexe no kernel, mas gasta a CPU que mede e impede o estado de repouso. Rejeitada.
- **O `cockpit` continuar lendo cada fonte:** ele teria de ganhar mais capabilities, e a IA precisaria de outro caminho para os mesmos números. Rejeitada.

## Consequências

- Mudança pequena no kernel, no caminho do ocioso (Opus/high): a medição do IPC em KVM tem de ficar igual, dentro do gate de 5 %.
- O `cockpit` deixa de ler o `netd` direto e perde a necessidade `svc:optimus.net.Socket@1`.
- Fecha o primeiro item em aberto do aceite do M7.
- Qualquer mudança no que está acima exige ADR nova.

## Decisões aprovadas

1. Página de contadores do kernel entregue por capability, sem syscall nova.
2. `statd` como único provedor de estado, com resolução de 1 s e 1 %.

## Notas de implementação (T-813, 2026-12-24)

- O layout está em `kabi::stats` e a leitura pronta para o `statd` em `ostd::stats`. Cada registro tem 32 bytes, então a página leva 127 CPUs. As de id maior (o kernel aceita até 256) ficam sem contadores, com aviso no boot.
- Além dos três contadores, o registro diz se a CPU está ociosa agora. Sem isso, quem lê não distingue uma CPU que dorme desde a última escrita de uma que trabalha desde então.
- Uma CPU ocupada não escreve, e os campos dela ficam parados até o próximo ocioso. O `statd` deve calcular a carga pelo relógio dele: `1 − Δ idle_at(agora) / Δ agora`, e não por `on_ns`. As trocas de contexto de uma CPU sempre ocupada também só aparecem quando ela volta ao ocioso.
- O tempo ligado é o relógio do kernel na última escrita, com zero para a CPU que não ligou.
- O `memcli`, que só entra na imagem do teste de pressão, também pede `kernel:stats`. É a prova de que o `root` e o `svcmgr` a entregam enquanto o `statd` (T-819) não existe.

## Notas de implementação (T-819, 2026-12-25)

- O `statd` serve `Status@1` e `Feed@1` no mesmo endpoint (o rótulo diz a interface), então quem fala com ele pede só `svc:optimus.sys.Status@1`. Uma thread não espera em dois endpoints.
- O bloco do `Feed` é uma tabela de uma linha (formato do token `instantaneo`) com as colunas `cpu`, `memoria`, `rede` (0 desconectada, 1 DNS seguro, 2 sem DNS, 3 DNS em claro), `dma_isolado`, `faltas_dma` e `reiniciados`.
- O `svcmgr` ganhou `health()` (1.7), só para quem provê `optimus.sys.Status`: serviços que partiram mais de uma vez e drivers parados pelo `driver_stop`, que o `devmgr` só usa numa falta de DMA.
- O disco sai zerado, que quer dizer desconhecido, até o `optfs` informar o espaço livre.
- As linhas de pressão de memória não entraram: os números vêm do `sys_info`.
- A cota do `statd` é de 512 KiB, sem heap.
- O `cockpit` lê o `Feed` a cada segundo e perde o `netd`. Sem o `statd`, mostra a memória e o isolamento que o kernel diz, a rede como desconectada e carga zero. O anel do processador passa a mostrar a carga.
