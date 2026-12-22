# ADR 0076: resolvedor do `netd` por DoT, sem chamada de volta ao `tlsd`

- Status: proposta (T-703; espera a aprovação do Eduardo antes de T-730)
- Data: 2026-12-22
- Origem: backlog do M7, T-703; pendência do item 4 da ADR 0073 (o `Tls.attach`). SDD v1.0, seção 10.1 ("DNS-over-TLS padrão") e linha N6 do modelo de ameaças
- Relaciona-se com: ADR 0007 (IPC síncrono), 0036 (anéis SPSC), 0067 (reconexão), 0068 (`netd` e `NetAccess`), 0070 (`tlsd`), 0073 (DoT pelo `tlsd`)

## Contexto

Desde a ADR 0073, quem usa `lib/odot` resolve por DoT, mas o `connect_name` do `netd` ainda consulta o DNS do DHCP em claro, por UDP e TCP. O item 4 daquela ADR esboçou a saída: o `netd` abre o socket interno ao servidor de DNS e entrega os anéis ao `tlsd` por um método `Tls.attach`, sem que o `tlsd` ligue de volta.

Esse esboço ainda trava. O `netd` e o `tlsd` têm uma thread cada (`max_threads = 1`), e o `tlsd` chama o `netd` a toda hora: cada `open` de um cliente comum abre o socket TCP no `netd` (`open`, `tx_ring`, `tx_signal`, `connect`). Se o `netd` chamar o `tlsd` no mesmo instante em que o `tlsd` está dentro de uma chamada ao `netd`, cada um espera o outro para sempre, mesmo que o `attach` em si nunca chame de volta. O IPC não tem chamada assíncrona, e o prazo opcional do `ipc_call` (ADR 0007) só troca o impasse por uma pausa: o `netd` inteiro, com todos os sockets, fica parado até o prazo vencer, e o `attach` falha sem motivo real. O único jeito de tornar o impasse impossível, e não só raro, é o grafo de chamadas síncronas entre os dois ter uma direção só.

## Decisão

1. **Uma direção só: o `tlsd` chama o `netd`, nunca o contrário.** O `netd` não recebe endpoint do `tlsd` e não chama ninguém além do driver e do `svcmgr`. É o `tlsd` quem se liga ao resolvedor do `netd`. O nome `Tls.attach` da ADR 0073 fica só como registro: o método novo mora no `netd`.
2. **O `tlsd` vira cliente do `netd` por conta própria, com uma regra só.** O manifesto do `tlsd` ganha `svc:optimus.net.Socket@1?` (opcional) e `net:access:dns=upstream`. A regra nova `dns=upstream` do `NetAccess` (ADR 0068, item 2) permite duas coisas e nada mais: chamar `attach_dns` e conectar por TCP ao servidor DoT configurado no `netd`, na porta dele. O `tlsd` não ganha acesso a nenhum outro destino; as conexões dos clientes continuam saindo com o `NetAccess` de cada cliente (ADR 0070, item 1).
3. **O enlace DoT.** Ao partir, o `tlsd` pede o endpoint do `netd` ao `svcmgr` (`Supervisor.connect`); se o `netd` ainda não subiu, tenta de novo a cada segundo. Com o endpoint, ele lê o servidor configurado (`dns_upstream()`: IP, porta, nome e `pin`), abre a sessão TLS com ele pelo caminho normal (socket do `netd`, handshake da ADR 0070, `pin` ou cadeia da ADR 0071) e então chama `attach_dns`. A conexão é única e persistente, com várias consultas em voo (RFC 7858). Se cair, o `tlsd` reconecta com espera crescente de 1 a 30 s e refaz o `attach_dns`.
4. **Anéis do enlace, pela regra de quem consome cria (ADR 0036).** O `tlsd` cria o anel de consultas (ele o consome) e o entrega em `attach_dns(consultas, wake)`; o `netd` cria o anel de respostas (ele o consome) e o devolve em `dns_ring(enlace)`, com o `SIGNAL` em `dns_signal(enlace)`, no mesmo padrão de `Tls.open`, `tx_ring` e `tx_signal`. Um `attach_dns` novo substitui o anterior, como o reanexo da ADR 0067: o `netd` larga os anéis velhos e repete as consultas pendentes no enlace novo.
5. **O `tlsd` é um cano.** Ele só move mensagens com o prefixo de 2 bytes de tamanho (RFC 7858) entre os anéis e a sessão TLS; não lê DNS. Quem monta a consulta, sorteia o ID (`secure_fill`), junta os bytes (`odot::Reader`) e confere a resposta como entrada hostil (`onet::dns::parse_response`) é o `netd`, como hoje no UDP. Cache, cache negativo, política por nome e a conferência de *rebinding* não mudam.
6. **O `connect_name` passa a ser DoT.** Com o enlace no ar, toda consulta do resolvedor vai por ele. Sem enlace (sem `tlsd`, sem servidor configurado, handshake falhou), o comportamento é a política de sistema do item 7. Uma consulta que não volta em 1 s é repetida, até 3 vezes; esgotadas, o cliente recebe o evento 3 com um argumento novo, 7 ("DNS seguro indisponível"), diferente do 5 ("nome não resolveu").
7. **Servidor e queda em claro são configuração do sistema, falhando fechado.** O arquivo `netd.dns` do bootfs diz o servidor DoT (`dot=<ip>:<porta>`, `nome=` ou `pin=` com o SHA-256 do SPKI) e a queda (`claro=nega` ou `claro=permite`). O padrão é `claro=nega`: sem enlace, `connect_name` falha com o argumento 7 e nada sai em claro. O DNS que o DHCP entrega nunca vira servidor DoT sozinho, porque não há como autenticá-lo. Com `claro=permite`, o resolvedor volta ao UDP e TCP de hoje e o `netd` publica esse estado em `Config.status()`, para o Cockpit mostrar "DNS em claro".
8. **Partida e quedas.** Nada muda na ordem de partida: o `tlsd` não depende do `netd` para subir, só para o enlace. Se o `netd` morre, o `tlsd` recebe `PeerClosed`, reconecta pelo `svcmgr` e refaz o enlace. Se o `tlsd` morre, as consultas do `netd` esgotam o prazo do item 6 e o enlace volta quando o `tlsd` reiniciado chamar `attach_dns`. Em nenhum dos dois casos alguém espera o outro dentro de uma chamada.
9. **Teste.** O servidor DoT do `tools/tlshost` (ADR 0073, item 5) serve de upstream na imagem de teste, por `pin`. A T-730 cobre: `connect_name` resolvido por DoT, a resposta com ID trocado recusada, `claro=nega` sem enlace dando o argumento 7, e `claro=permite` voltando ao UDP. Os cenários atuais que resolvem pelo DNS do *slirp* usam `claro=permite` no próprio `netd.dns` de teste.

## Alternativas consideradas

- **O esboço da ADR 0073 (`netd` chama `Tls.attach`):** o `attach` não chama de volta, mas a chamada do `netd` pode cruzar com uma chamada do `tlsd` ao `netd` em andamento. Rejeitada: o impasse fica raro, não impossível; com prazo na chamada, vira uma pausa da pilha IP inteira.
- **Uma segunda thread no `netd` só para falar com o `tlsd`:** quebra `max_threads = 1` e põe estado compartilhado na pilha IP. Rejeitada.
- **TLS dentro do `netd`:** as chaves de sessão sairiam do `tlsd` (ADR 0017, SDD 10.3). Rejeitada.
- **Um processo `dotd` entre os dois:** mais um serviço e mais uma regra de política para o mesmo cano do item 5. Rejeitada.
- **DoT oportunista ao DNS do DHCP, sem autenticação:** cifra contra quem só escuta, mas não contra quem intercepta, que é a ameaça N6. Pode voltar como modo explícito depois, nunca como padrão.

## Consequências

- `socket.oidl` ganha `attach_dns`, `dns_ring`, `dns_signal` e `dns_upstream` (`Socket@1.1`), aceitos só com a regra `dns=upstream`; o evento 3 ganha o argumento 7.
- O `tlsd` passa a ter um enlace próprio, e o teto de memória dele (5 MiB) precisa caber uma sessão a mais; a T-730 confere.
- A imagem de uso real precisa de um servidor DoT configurado para resolver nomes. Escolher qual, no primeiro boot, é trabalho do M8 em diante; até lá, `netd.dns` é editado na imagem.
- O risco nomeado na ADR 0073 (cliente com `connect=<nome>` consultar em claro) some com `claro=nega`.
- Qualquer mudança no que está acima exige ADR nova.

## Decisões para aprovação

1. Só o `tlsd` chama o `netd`; o método novo (`attach_dns`) é do `netd`, e o `Tls.attach` da ADR 0073 não é feito.
2. O `tlsd` ganha a regra `dns=upstream`, que só serve ao enlace DoT.
3. Padrão `claro=nega`: sem servidor DoT configurado, `connect_name` falha em vez de consultar em claro.
