# ADR 0082: Cota de páginas grandes, separada do heap do kernel

- Status: aceita (aprovada pelo Eduardo em 2026-12-24)
- Data: 2026-12-24
- Origem: backlog do M8, T-802 (SDD v1.0, seções 6.1, 6.3, 6.4, 9.4 e 12.12)
- Relaciona-se com: ADR 0006 (cobrança em `MemoryQuota`), 0021 (`oie`), 0034 (manifesto), 0038 (`memd` e pressão), 0043 (cota de dispositivo), 0084

## Contexto

Toda a memória dos processos sai hoje da cota raiz, e a cota raiz é calculada do limite do heap do kernel (`kcap::init`: o heap livre menos 1/8). O limite é de 92 MiB (`DEFAULT_LIMIT_MIB`), seja qual for a RAM da máquina. Ele subiu de 52 para 92 MiB desde novembro, conforme entravam serviços, e a conta apertada deixou a `main` vermelha em 2026-12-24 (corrigida no PR #317).

Um modelo Q4 de 350 milhões de parâmetros ocupa 226 MiB e um de 3 bilhões, 2,1 GiB. Eles não cabem nessa cota. Subir o limite do heap para gigabytes não serve: ele existe para que nenhum processo esgote a memória do próprio kernel criando objetos, e a proteção sumiria.

Há mais dois custos. Cada página de 4 KiB de um `MemoryObject` leva 8 bytes de lista de frames no heap do kernel (4 MiB de lista para 2 GiB de pesos) e uma entrada de tabela de páginas por processo que a mapeia. E percorrer 2 GiB em páginas de 4 KiB a cada token estoura o TLB. O kernel já usa páginas de 2 MiB no mapa direto, mas não as oferece ao usuário.

## Decisão

1. **Uma terceira classe de `MemoryQuota`: a cota de páginas grandes.** Ao lado da cota comum e da de dispositivo (ADR 0043), que já existe como classe própria. Ela conta blocos físicos de 2 MiB e só serve para criar `MemoryObject` com tamanho múltiplo de 2 MiB. Qualquer outro `obj_create` com ela dá `WrongType`. `SPLIT` funciona como nas outras.
2. **Reserva feita no boot.** O kernel separa os blocos de 2 MiB antes de partir o `root`, quando a memória ainda não está fragmentada, e os guarda numa reserva própria. Tamanho: `paginas=<MiB>` na linha de comando ou, sem ela, a RAM livre menos 192 MiB, arredondada para baixo; máquina com menos que isso fica com reserva zero. Um pedido dentro da cota nunca falha por fragmentação.
3. **Custo no heap limitado por construção.** O objeto guarda uma entrada por bloco de 2 MiB. Mesmo com um objeto por bloco, 8 GiB dão no máximo 4096 objetos. O kernel desconta esse teto da reserva dele no boot, então a cota comum não paga nem é enganada por esses metadados.
4. **Mapeamento em páginas de 2 MiB.** `vm_map` de um objeto desses exige endereço, deslocamento e tamanho múltiplos de 2 MiB e usa folhas de 2 MiB. `EXEC` é recusado sempre. `LAZY` não existe nessa classe: a página está presente desde a criação.
5. **Zeradas na criação.** Os blocos são zerados em fatias preemptíveis (ADR 0009), antes de qualquer mapeamento, e voltam à reserva quando o objeto morre.
6. **Nenhuma syscall nova.** O `root` recebe a cota numa entrada nova da tabela de partida, como as linhas de pressão (ADR 0038, item 5), e a passa ao `svcmgr`. O manifesto ganha a necessidade `mem:pages:<N>MiB`, que o `svcmgr` atende com `SPLIT`. Sem reserva suficiente, o serviço não parte, com o motivo no log.
7. **Pressão de memória.** Os quadros da reserva saem do total usado para calcular os níveis baixo e crítico. Senão a reserva cheia pareceria falta de memória e o `memd` soltaria caches à toa.
8. **Cota comum.** Continua ligada ao heap como hoje. Os serviços de IA que não guardam pesos nem cache KV ficam nela, e o limite do heap sobe pelo que a T-812 medir.

## Alternativas consideradas

- **Subir `kheap=` conforme a RAM:** uma linha de código, mas um processo com cota de gigabytes poderia encher o heap do kernel com objetos pequenos. Rejeitada.
- **Cota comum com dois contadores (bytes do kernel e frames de usuário):** é o desenho mais limpo a longo prazo e tiraria todos os serviços do limite do heap. Muda a cobrança de todos os objetos, o `root`, o `svcmgr` e os testes de cota, num marco que já é grande. Fica registrada como próximo passo, se o heap voltar a subir a cada serviço.
- **Pesos mapeados do disco com páginas vindas sob demanda pelo `memd`** (o "sem cópia" do SDD 9.4 e 12.12): no OptFS cifrado sempre há uma cópia, a da decifração, e cada token percorre o modelo todo, então nada fica fora da memória. Só serviria para modelos maiores que a RAM. Adiada.
- **Páginas de 1 GiB:** poucas CPUs do Lite têm, e a reserva perderia granularidade. Rejeitada.

## Consequências

- O kernel ganha uma reserva, uma classe de cota e folhas de 2 MiB para usuário. É código crítico: Opus/high, com testes de kernel de isolamento, de devolução da reserva e de `vm_unmap` com shootdown.
- A memória da reserva não serve a mais nada enquanto os modelos não a usam. No Lite de 512 MiB isso são uns 300 MiB parados se a IA estiver desligada; quem não usa IA parte com `paginas=0`.
- A frase "pesos mapeados do disco sem cópia" da ADR 0021 passa a valer entre processos (o `oie` mapeia o que o `modeld` carregou), não entre disco e memória.
- Qualquer mudança no que está acima exige ADR nova.

## Decisões aprovadas

1. Cota própria de blocos de 2 MiB, reservada no boot, só para objetos grandes.
2. Padrão da reserva: RAM livre menos 192 MiB, ajustável por `paginas=`.
3. Pesos carregados inteiros na memória, sem paginação sob demanda na v1.

## Notas da implementação (T-812, 2026-12-25)

- **Páginas inteiras.** Uma página de 2 MiB não se parte: endereço, tamanho e
  início no objeto são múltiplos de 2 MiB, e `vm_unmap` ou `vm_protect` com um
  corte no meio de uma delas dá `InvalidArgument`. `EXEC` dá `AccessDenied`.
- **Tabelas vazias.** Onde antes houve páginas de 4 KiB fica uma tabela vazia.
  O `vm_map` de um objeto grande a tira, invalida em todas as CPUs e só então
  a devolve, porque a CPU guarda em cache também as entradas intermediárias.
- **Entrega.** O kernel põe a cota da reserva na tabela de partida do `root`
  (`KIND_PAGES_QUOTA`), com `CREATE` e `SPLIT`; sem reserva, a entrada não
  existe. O `root` a passa ao `svcmgr` na resposta do anúncio.
- **Manifesto.** `mem:pages:<N>` aceita múltiplos de 2 MiB, no máximo um por
  serviço e por perfil de máquina (ADR 0097), com `?` se for opcional. No `Boot` é um `CapDesc` de `kind` 2 com a
  posição dele em `needs`. Sem reserva que chegue, o serviço não parte e o
  `svcmgr` diz quanto faltou; com `?`, parte sem a cota.
- **Partida sem reserva.** Quem não parte por falta de páginas grandes, e quem
  depende dele, fica de fora sem segurar os níveis seguintes: uma máquina de
  pouca RAM ou com `paginas=0` parte com o resto.
- **Reinício.** O serviço que cai recebe a mesma cota de volta, como a comum:
  se outro processo ainda mapeia os pesos, eles seguem cobrados dela. Uma
  tentativa de reinício que falha não perde a cota.

## Notas da medição (T-888, 2026-12-26)

- **O heap do kernel sobra.** Com todos os serviços do M8 ele usa 7,9 dos
  176 MiB. O limite existe para a cota raiz, que sai dele.
- **Folga do kernel.** Era 1/8 do heap (22 MiB); passou a no máximo 6 MiB, e a
  cota raiz foi de 154 para 170 MiB sem subir o heap nem tirar da reserva.
- **O que limita é a RAM do Lite.** Com 512 MiB e 290 MiB para `modeld` e
  `oie`, sobram uns 195 MiB. A alternativa dos dois contadores não abriria
  espaço nessa máquina; a ADR 0096 propõe de onde tirá-lo.
- **Conferência no build.** O xtask soma os `mem:quota` da imagem e falha com a
  conta quando ela passa de `SVCMGR_QUOTA`.
