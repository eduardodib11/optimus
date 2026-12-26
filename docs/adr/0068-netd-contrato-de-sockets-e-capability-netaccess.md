# ADR 0068: `netd`, contrato de sockets e capability `NetAccess`

- Status: aceita; revisada e aprovada pelo Eduardo em 2026-11-16 (T-606)
- Data: 2026-11-16
- Origem: backlog do M6, T-602 (SDD v1.0, seções 10, 10.2 e 14.4)
- Relaciona-se com: ADR 0011 (sem root), 0017 (pilha de rede própria), 0034 (manifesto e corretor do `svcmgr`), 0036 (anéis SPSC), 0060 (laço dos drivers), 0064 (`NetDevice`)

## Contexto

A ADR 0017 manda a pilha inteira para o `netd` em espaço de usuário e a ADR 0064 já define o `NetDevice` (quadros por anéis). Falta dizer como um cliente pede um socket, onde mora a política de saída (`NetAccess`) e como os dados passam sem cópia. O SDD (14.4) fixa o manifesto do `netd`: `provides = ["optimus.net.Socket@1", "optimus.net.Config@1"]`, prioridade 150, `restart = "always"`.

## Decisão

1. **Um processo, uma capability de entrada.** O `netd` é o único cliente do `NetDevice` (ADR 0064). Os clientes falam com ele por `optimus.net.Socket@1`; ninguém mais vê quadros. A configuração (`Config@1`: endereços, rotas, DNS, estado do enlace) é um contrato separado, só leitura para clientes comuns e escrita para o `svcmgr` e a UI de rede.
2. **`NetAccess` é um endpoint com badge, sem objeto novo no kernel.** O corretor do `svcmgr` (ADR 0034) entrega ao cliente um endpoint do `netd` cujo badge identifica uma política registrada no `netd` pelo manifesto do cliente: lista de destinos (nome, faixa de IP, porta, protocolo), limite de conexões e taxa. A política mora no `netd`; o kernel não muda e a ABI v1 também não. Derivar só reduz: o cliente pode repassar uma versão mais estreita, nunca mais larga.
3. **Negado por padrão.** Sem `NetAccess` não há socket. Entrada é bloqueada: um `listen` só é aceito para serviços listados no manifesto e aprovados pelo usuário (SDD 10.2). Todo destino é checado na criação da conexão e a cada resolução de nome (o nome resolvido tem de cair na lista, o que impede *DNS rebinding* para destinos não listados).
4. **Dados por anéis, controle por IPC.** `connect`, `listen`, `accept`, `close` e `shutdown` são chamadas IPC. Cada socket tem dois anéis SPSC (ADR 0036) de bytes, `tx` e `rx`, criados pelo cliente e ligados com a `Notification` dele. Datagramas UDP usam registros delimitados no mesmo anel. Janela do TCP e anel não são acoplados: o `netd` só anuncia janela do tamanho do espaço livre do `rx`.
5. **Cotas.** Memória de socket sai da `MemoryQuota` do `netd` (32 MiB no manifesto do SDD), com teto por cliente definido na política. Estouro recusa novos sockets; não derruba o `netd`.
6. **Morte e reinício.** Se o `netd` morre, os clientes recebem `PeerClosed` e as conexões TCP se perdem (sem estado persistente, ADR 0067 como modelo). O `svcmgr` reinicia o `netd`; o `NetDevice` aceita novo `attach_rx`. Se o cliente morre, o `netd` fecha os sockets dele (RST) e libera os anéis.
7. **IA sem rede direta.** Nenhum processo `ai-*` recebe `NetAccess`. O `ai-exec` o tem, com política e auditoria (SDD 10.2 e 12).
8. **Auditoria.** Cada decisão de política (aceita ou negada) vai para o `logd` com cliente, destino e motivo, sem conteúdo dos dados.

## Alternativas consideradas

- `NetAccess` como objeto do kernel: daria revogação nativa, mas põe política de rede na base de confiança e muda a ABI v1. Rejeitada; a revogação é feita pelo `netd`, que fecha os sockets do badge.
- Sockets por mensagem IPC (um `send` por pacote): mais simples, mas a ≥ 1 µs por chamada limita a vazão. Rejeitada a favor dos anéis.
- Política dentro do `svcmgr`: o `svcmgr` não deve ver tráfego nem destinos em tempo de execução. Rejeitada.

## Consequências

- O `oidlc` ganha `socket.oidl` e `netconfig.oidl` em `idl/optimus/`.
- O manifesto precisa de uma necessidade `net:access` com a política; o compilador de manifestos e o corretor aprendem o formato (T-637).
- O `tlsd` (ADR 0070) é cliente do `netd` e serve TLS aos demais; o cliente de TLS também precisa de `NetAccess`.
- Qualquer mudança no que está acima exige ADR nova.

## Notas de implementação (T-637, 2026-11-16)

Detalhes que a decisão deixava abertos; nenhum muda o que está acima.

- **Como a política chega ao `netd`.** A necessidade `net:access:<texto>` do manifesto (`NeedKind::Net`, kind 6 no OMAN v1; o campo `name` leva o texto) não vira capability. O `netd` pergunta ao `svcmgr` com `Supervisor.net_policy(id)` (1.4) na primeira chamada de cada badge e guarda a resposta; só quem provê `optimus.net.Socket@1` recebe, e um serviço sem a necessidade recebe o texto vazio, que é "sem política": nada é permitido. Assim o `svcmgr` continua sem ver tráfego nem destinos em tempo de execução, e a política sobrevive ao reinício do `netd`, que a pede de novo.
- **Formato do texto** (`onet::policy`, validado no build pelo `mkmanifest`): itens separados por `;`: `connect=<tcp|udp>:<destino>:<portas>` (destino: IPv4, faixa `a.b.c.d/n`, `*`, nome ou `*.sufixo`; portas: `80`, `1-1024` ou `*`), `listen=tcp:<portas>`, `conns=N` (sockets abertos, padrão 8) e `rate=N` (novas conexões por segundo, padrão 10). Até 8 regras `connect` e 4 `listen`.
- **Um endpoint só.** O `netd` atende um endpoint com recepção de prazo curto (como o `storaged`, ADR 0060) e despacha pela interface do rótulo, então `Config@1` (só leitura) é servida no mesmo endpoint de `Socket@1` e o manifesto provê só `Socket@1`. A separação em dois endpoints espera uma espera combinada em mais de um endpoint, que o kernel ainda não tem; a escrita de `Config@1` (DHCP) chega com a T-633.
- **Quem cria cada anel.** O anel de recepção é do cliente (ele o consome e o cria, na cota dele) e o `netd` o abre como produtor; o de transmissão é do `netd` (ele o consome e o cria, da `MemoryQuota` dele, 12 KiB por socket) e o cliente o abre como produtor. É a regra da ADR 0036: quem consome cria o anel. A memória do `rx` sai da cota do cliente, não da do `netd`; o teto de memória por cliente fica então em `conns` (item 5).
- **Sem acordar o `netd` por anel.** O `netd` dorme em `recv` com prazo de 1 ms (com socket aberto) ou 10 ms (sem), como o `storaged` (ADR 0060), e olha todos os anéis a cada volta. `tx_signal` existe por simetria com o `NetDevice`; o sinal não é necessário.
- **`close` e o dono.** Um cliente que reinicia (geração nova do mesmo serviço) faz o `netd` fechar o que a geração anterior deixou aberto (item 6); o morto sem reinício é notado como diz a nota da T-736, abaixo (o `netd` não tem o `CapSpace` dele para ligar a uma `Notification`).
- **UDP conectado.** O `connect` fixa o par e só os datagramas dele chegam; datagrama para o `netd` de outra origem recebe "porta inalcançável". `sendto` e `listen` UDP ficam para quando houver uso (o DNS do `netd` fala UDP por dentro, sem socket de cliente).

## Notas de implementação (T-638 e T-639, 2026-11-16)

- **Entrada (T-638).** `listen(sock, port)` põe um socket TCP a escutar e só vale com `listen=tcp:<portas>` na política do cliente; sem isso é `Denied` e a entrada continua bloqueada (a pilha responde RST a quem bate numa porta sem escuta). Quando chega uma conexão, o `rx` do socket que escuta recebe o evento 4; o cliente abre um socket novo (que conta nos `conns`) e chama `accept(listener, sock)`, que liga a conexão a ele. Uma conexão por vez fica esperando `accept`; as outras ficam no backlog da escuta (4). Fechar a escuta reinicia as que ninguém aceitou.
- **Taxa e limite (T-638).** `rate=N` é um balde de fichas (rajada de N, N fichas por segundo) por cliente, gasto em `connect`, `connect_name` e `accept`. Sem ficha, `Limit` e a conexão de entrada é reiniciada. `conns=N` limita os sockets abertos. Os dois são por cliente: quem passa do limite é contido sem tirar nada dos outros.
- **Auditoria (T-638).** Cada decisão (`connect`, `connect_name`, `listen`, entrada aceita ou recusada) vai ao log do kernel, que o `logd` guarda: cliente, destino e motivo, nunca dados.
- **`connect_name` (T-639).** O cliente pede a conexão por nome (`optimus.net.Socket@1`). A política é a do nome (`connect=<proto>:<nome>:<portas>`); fora dela é `Denied` na hora, sem consulta. O `netd` resolve pelo DNS que o DHCP deu (no QEMU, o *slirp* em 10.0.2.3) e conecta ao primeiro endereço aceitável; o resultado chega no `rx` (evento 1, ou 3 com argumento 5 se o nome não resolveu, ou 6 se resolveu só para endereço interno). Não há `resolve` solto: o endereço de um nome nunca chega ao cliente, então ele não pode usá-lo fora da política.
- **Rebinding (T-639).** Um nome que resolve só para endereço interno (0/8, 10/8, 100.64/10, 127/8, 169.254/16, 172.16/12, 192.168/16, grupos e reservados) é recusado, salvo se a política também lista aquele IP em uma regra `connect`. Assim um nome público que passa a apontar para a máquina ou para a rede interna não vira caminho para elas.
- **`*` só alcança endereço público (T-852).** O destino `*` vale para qualquer nome, mas não casa com endereço interno: sem isso, `connect=tcp:*:443` (o do `fetchd`, ADR 0090) listaria também todo endereço interno e anularia a regra acima. Quem precisa de um endereço interno o lista por IP ou faixa.
- **Resolvedor (T-639).** `onet::resolver`: consulta `A` por UDP com ID e porta de origem sorteados do DRBG (`secure_fill`, dois sorteios independentes), até 3 envios com 1 s de espera (o seguinte servidor DNS a cada repetição), retorno por TCP se a resposta vem truncada, cache com TTL (no máximo 1 dia) e cache negativo de 30 s. A resposta só vale se vem do servidor consultado, da porta 53, com o ID certo e a pergunta igual; `dns::parse_response` segue só a cadeia de `CNAME` que parte do nome pedido e ignora o resto. Resposta falsa é descartada em silêncio e a consulta segue esperando a verdadeira.
- **Fuzz (T-641).** `fuzz/onet` tem alvos de libFuzzer para quadro, IPv4/ARP, TCP, ICMP, DHCP, DNS, remontagem e política, no noturno de 30 min; `onet::robustez` roda os mesmos pontos com entrada pseudoaleatória em todo `cargo test`. ND e IPv6 entram com a T-640.

## Notas de implementação (T-731, 2026-12-22)

O `netd` religa ao `virtio-net` que o `svcmgr` reinicia (ADR 0067, item 4); nada acima muda.

- **O `netd` nota a queda.** A cada 100 ms ele chama `info` no `NetDevice` com prazo de 20 ms. Só um erro do kernel (endpoint revogado, `PeerClosed`) vale como queda; prazo vencido é driver ocupado. Com o driver caído, o `netd` tenta a cada 100 ms: `connect` ao `svcmgr` (prazo de 50 ms) e o `attach` de sempre (`info`, `session`, anéis). O MAC do driver novo tem de ser o que a pilha já usa; senão a tentativa é descartada.
- **A pilha fica como está.** Endereço DHCP, rota, ARP e conexões TCP seguem; o que se perdeu na queda volta por retransmissão. O `Nic` novo usa o outro par de endereços de anel (`TX_VA` e `RX_VA` têm dois), porque o velho ainda está mapeado quando o novo se liga; depois o `netd` apaga as capabilities do velho e os mapas somem.
- **O driver novo parte limpo.** O `virtio-net` reiniciado reseta o dispositivo e solta os mapeamentos de DMA que o morto deixou no domínio antes de mapear de novo (como o `virtio-blk`, ADR 0072). Sem isso o `dma_map` falhava com `InvalidArgument` e o driver não voltava.
- **Teste.** `OPTIMUS_CAOS_NET_ALVO=virtio-net cargo xtask test caos-net` mata o driver no lugar do `netd`. O `netd` registra `driver de rede caiu` e `religou ao driver de rede`; o eco do host encerra a conexão em curso 25 s depois do instante da queda (ela pode sobreviver) e uma conexão nova tem de ecoar.

## Notas de implementação (T-736, 2026-12-22)

- **Morte de cliente.** A cada 500 ms o `netd` pergunta ao `svcmgr`, só pelos clientes com socket aberto, a geração da instância viva (`Supervisor.instance(id)`, 1.6; 0 se não há nenhuma), com prazo de 20 ms. Geração diferente da registrada quer dizer que o dono morreu: o `netd` reinicia as conexões (RST), solta os anéis e esquece a política, como manda o item 6. Sem resposta, nada muda. Como no `net_policy` (1.4), só quem provê `optimus.net.Socket@1` recebe a resposta, e o `svcmgr` continua sem ver tráfego. Desde a T-855 quem provê `optimus.mem.Mem@1` também recebe a resposta (nota na ADR 0038). A geração nova do mesmo serviço também passa a fechar com RST.
