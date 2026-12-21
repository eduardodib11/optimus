# ADR 0073: DNS sobre TLS (DoT) pelo `tlsd`

- Status: aceita (2026-12-21, aprovada pelo Eduardo; T-656)
- Data: 2026-12-18
- Origem: backlog do M6, T-656 (SDD v1.0, seção 10.1 e linha N6 do modelo de ameaças)
- Relaciona-se com: ADR 0068 (`netd`, `connect_name`), 0069 (item 1: "DoT pelo `tlsd`"), 0070 (`tlsd`)

## Contexto

O SDD pede DoH/DoT como padrão contra DNS envenenado (N6). O resolvedor do M6 (T-639, `onet::resolver`) mora dentro do `netd`: UDP, retorno por TCP, cache, política por nome e a conferência de *rebinding*. O `tlsd`, por outro lado, é cliente do `netd`: abre os sockets TCP dele pelo endpoint do cliente (ADR 0070, item 2).

O `netd` não pode chamar o `tlsd` por IPC síncrono: o `open` do `tlsd` chama o `netd` de volta (`open`, `tx_ring`, `tx_signal` e `connect`) enquanto o `netd`, o único atendente do próprio endpoint, espera a resposta. Os dois ficariam parados. Uma thread a mais no `netd` não serve (`max_threads = 1` em todos os serviços) e uma chamada assíncrona não existe no IPC (ADR 0007).

## Decisão

1. **O DoT é cliente de `Tls@1`.** Quem precisa resolver abre uma conexão com o `tlsd` para o servidor de DNS na porta 853, com o `pin` do SPKI dele (ou a cadeia, quando houver hora), e fala RFC 7858: cada mensagem DNS leva um prefixo de 2 bytes de tamanho, e uma conexão atende quantas consultas vierem. O `tlsd` não muda: o DoT é só mais um uso do contrato de texto claro.
2. **`lib/odot` faz o enquadramento e a conferência**, sem E/S: monta a consulta `A` (`onet::dns::build_query`), junta os bytes que voltam pelo anel até haver uma mensagem inteira (`Reader`, no máximo 1 KiB) e confere a resposta com `onet::dns::parse_response`, que já trata a resposta como entrada hostil (ID, pergunta, cadeia de `CNAME`). A resposta com ID errado é recusada (`WrongId`), como no UDP. O ID da consulta vem do sorteio do kernel (`secure_fill`).
3. **A política é a do cliente.** A conexão para o servidor de DNS passa pelo `netd` com o `NetAccess` do cliente (`connect=tcp:<servidor>:853`). Sem essa regra o cliente não resolve por DoT, e nada cai para UDP por conta própria: a queda para UDP/TCP continua sendo a regra de nome do `netd` (`connect_name`), que o cliente escolhe de propósito.
4. **O `connect_name` do `netd` fica em UDP/TCP no M6.** Fazer dele DoT sem chamada de volta pede um desenho próprio: o `netd` abre o socket interno ao servidor de DNS e entrega os anéis ao `tlsd` (um método `Tls.attach`), sem que o `tlsd` ligue de volta. Isso muda o contrato do `tlsd`, o modelo de anéis do `netd` e a ordem de partida, então fica para o M7 com ADR própria. Até lá, o "padrão DoT" vale para quem usa `odot` e o resolvedor do `netd` é a queda explícita.
5. **Servidor de teste.** O `tools/tlshost` ganha um servidor DoT (porta base + 3): `dot.optimus.test` responde 10.9.9.9, `falso.optimus.test` responde com o ID trocado e o resto dá `NXDOMAIN`; a mesma conexão serve as três consultas.

## Consequências

- O `tlsd` e o `netd` não ganham método novo; só a biblioteca `odot` e os casos de teste entram.
- O aceite da T-656 (resolver pelo servidor DoT de teste do host) vale pela imagem: o `netcli` resolve, recebe `NXDOMAIN` e recusa a resposta falsa, por um `tlsd` e um `netd` reais (`cargo xtask test virtio`).
- O que falta para o DoT ser padrão do `connect_name` está nomeado no item 4; o risco de deixar assim é um cliente com `connect=<nome>` ainda consultar em claro. A política por nome continua valendo e o cache negativo e o ID sorteado limitam o envenenamento, mas não o eliminam.
