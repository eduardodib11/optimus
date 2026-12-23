# ADR 0080: o `netd` solta o socket quando o intermediário que o abriu morre

- Status: aceita (aprovada pelo Eduardo em 2026-12-22)
- Data: 2026-12-22
- Origem: pendência da T-732 (PR #287)
- Relaciona-se com: ADR 0068 (`netd` e `NetAccess`, item 6 e nota da T-736), 0070 (`tlsd`)

## Contexto

O `tlsd` abre o socket TCP pelo endpoint do `netd` que o cliente entrega (ADR 0070), para que valha a política `NetAccess` do cliente. O badge que o `netd` vê é, portanto, o do cliente: o dono do socket é o cliente, e nada diz que o `tlsd` o está usando.

Se o `tlsd` morre, o cliente segue vivo. A varredura da T-736 pergunta ao `svcmgr` só pelos donos, então o socket fica aberto até o cliente fechar ou reiniciar, e conta no teto `conns` dele. O cliente nem sabe o número do socket, que foi o `tlsd` que escolheu: a suíte `caos-tlsd` hoje fecha todos os números às cegas.

O `netd` não tem como deduzir o intermediário sozinho. Ele não tem o `CapSpace` do `tlsd`, e as capabilities dos anéis seguem válidas nele depois da morte (ADR 0028). É preciso que o intermediário se declare.

## Decisão

1. **`open_for(proto, rx, wake, holder)` no `socket.oidl` (`Socket@1.2`).** Igual ao `open`, e o `netd` guarda no socket também o `holder`: o badge (geração e id) de quem o usa em nome do dono. É uma chamada só, para não haver socket aberto e ainda sem `holder`.
2. **O `tlsd` usa `open_for`** nas conexões de clientes, com o badge do endpoint do `netd` que o próprio `tlsd` recebeu do `svcmgr` (`cap_info`). O enlace DoT não muda: o dono dele já é o `tlsd`.
3. **A varredura da T-736 olha os dois.** A cada 500 ms o `netd` pergunta `Supervisor.instance(id)` também pelos `holder`. Geração diferente: RST e solta os anéis **só dos sockets daquele `holder`**; o cliente mantém a política e os outros sockets.
4. **Política e posse não mudam.** O `holder` não dá direito nenhum. O dono continua sendo o cliente, e a política conferida é a dele.
5. **O `holder` não é autenticado, e não precisa.** Quem chama só pode marcar um socket que ele mesmo abre no próprio badge. Um valor falso faz o próprio socket ser fechado cedo demais (ou não ser fechado, como hoje).
6. **Sem `netd` no `tlsd`** (dependência opcional, ADR 0076), o `tlsd` usa `open` e fica o comportamento de hoje.
7. **Teste.** A `caos-tlsd` passa a exigir que o `netd` feche o socket do handshake perdido e que o `netcli` ache zero órfãos; um teste do `lib/onet` cobre que os outros sockets do cliente continuam.

## Alternativas consideradas

- **Só no `netd`, adivinhando pelo `kind` do anel de recepção do `tlsd`:** não muda o contrato, mas transforma um detalhe do anel em identidade, e ainda exige saber qual geração do `tlsd` abriu cada socket. Rejeitada.
- **Fechar todos os sockets do cliente quando o `tlsd` morre:** derruba conexões que não passam pelo `tlsd`. Rejeitada.
- **Deixar o cliente limpar:** ele não sabe o número do socket. Exigiria o mesmo método novo no `tls.oidl` e confiaria em cada cliente. Rejeitada.
- **Aviso de morte no kernel** (o `netd` notar que o par de um anel morreu): serviria a outros serviços, mas é mudança no kernel para um caso que o `svcmgr` já resolve. Rejeitada por ora.

## Consequências

- `socket.oidl` ganha um método; `open` segue igual e clientes antigos não mudam.
- O `netd` faz no máximo uma pergunta a mais ao `svcmgr` por intermediário a cada 500 ms. O `svcmgr` não muda.
- O prazo para soltar o socket é o da varredura: até cerca de meio segundo depois da queda.

## Notas de implementação

- O `holder` vem de `cap_info` no canal de controle do `tlsd` com o `svcmgr`, que leva o mesmo badge (ADR 0034). Assim não depende do endpoint do `netd` que o `tlsd` pede para o DoT, e o caso do item 6 não acontece.
