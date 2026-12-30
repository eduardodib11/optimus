# ADR 0106: o kernel barra quem passa do `max_threads` e do `ipc_rate` do manifesto

- Status: proposta
- Data: 2026-12-30
- Origem: T-908; SDD v1.0, seções 6.7, 13.2 e 14.4; ameaça K6 (inundação de IPC)
- Relaciona-se com: ADR 0035 (itens 5 e 7), 0034, 0058

## Contexto

O manifesto de cada serviço traz `max_threads` e `ipc_rate` (SDD 14.4), e nenhum dos dois vale hoje:

- **`max_threads`:** o kernel já tem o limite no `CapSpace` (ADR 0035, item 5), mas o `svcmgr` cria todo processo com 0, que é "sem limite".
- **`ipc_rate`:** a ADR 0035, item 7, o deixou informativo no M3, porque contar no caminho rápido custaria parte da meta de 1 µs, e pediu uma decisão depois. Nenhum manifesto do repositório o declara.

Além disso, os dois limites teriam um furo: um serviço com `CREATE` na própria cota pode criar outro `CapSpace`, sem limite, e pôr threads nele.

## Decisão

1. **`max_threads`.** O `svcmgr` passa o valor do manifesto ao criar o `CapSpace`. Vale o que a ADR 0035 já diz: a thread além do limite não parte, com `QuotaExceeded`. O `root` e o `svcmgr` seguem sem limite.
2. **Como o `ipc_rate` chega ao kernel.** Em `obj_create(quota, CapSpace, args)`, os 32 bits altos de `args` passam a ser o `ipc_rate`, em mensagens por segundo (0 = sem limite); os 32 baixos seguem sendo o limite de threads. Hoje um valor com os bits altos é recusado, então nenhum programa muda de sentido e a ABI v1 continua com as mesmas syscalls. O limite não muda depois de criado.
3. **O que conta.** `ipc_call` e `ipc_send` para um `Endpoint`, somando todas as threads do processo, inclusive a tentativa que termina sem par (`WouldBlock`, `TimedOut`). Não contam:
   - a resposta pelo `Reply`, porque alguém a pediu e barrá-la prenderia o cliente;
   - `ipc_recv` e as notificações, que não enfileiram mensagem em ninguém;
   - a mensagem de falta de página que o kernel manda em nome da thread.
4. **Como conta.** Um saldo por processo, dentro do `CapSpace`. Cada envio tira 1. Quando o saldo zera, o kernel lê o relógio e repõe `ipc_rate` × tempo desde a última reposição, até no máximo 1 s de mensagens. Quem manda até `ipc_rate` mensagens em qualquer janela de 1 s nunca é barrado. Quem abusa passa, num tempo de T segundos, no máximo `ipc_rate` × (T + 2) mensagens.
5. **O que acontece com quem passa.** O envio falha na hora com `QuotaExceeded`, antes de tocar no endpoint: o servidor não acorda e nada entra na fila. O serviço não é encerrado e volta a enviar quando houver saldo.
6. **Custo.** No `ipc_call` rápido entra só uma conferência e uma subtração, sob a trava do `CapSpace` que ele já toma. O relógio só é lido com o saldo zerado, no caminho comum. O `ipc_reply_recv` não muda. O PR do código mede em KVM, e a mediana da ida e volta não pode passar de 1 µs onde hoje não passa, nem subir mais de 10 ns.
7. **Valor de fábrica.** Manifesto sem `ipc_rate` passa a valer 200000, o número do exemplo do SDD. `ipc_rate = 0`, escrito, continua sendo "sem limite". Antes de ligar, o PR mede o pico de cada serviço da imagem, e quem chegar a mais da metade do valor declara o seu.
8. **Sem fuga por outro processo.** Um processo com algum dos dois limites não cria `CapSpace`: `obj_create` devolve `AccessDenied`. Hoje só o `root` e o `svcmgr`, que não têm limite, criam processos na imagem.

## Alternativas consideradas

- **Fazer quem passa esperar, em vez de receber erro:** o serviço não veria o limite, mas é uma espera nova na IPC, com prazo, encerramento e doação de tempo para combinar, e pediria mudar a `Ipc.tla`.
- **Contar por `Endpoint`, no servidor:** protege o servidor de todos ao mesmo tempo, mas um cliente ruim gastaria o saldo dos bons.
- **Cobrar do `SchedContext`** (a proposta da ADR 0035): o servidor já roda com o tempo de quem chama, o que limita CPU e não o número de mensagens. O manifesto promete mensagens por segundo.
- **Contar no `svcmgr` ou na `ostd`:** roda dentro do próprio serviço ou depende dele, e um serviço tomado ignora a conta.
- **O processo novo herdar a conta de quem o cria:** serve a quem precisar criar processos com limite, mas hoje ninguém precisa. Pode entrar depois sem quebrar esta regra.

## Consequências

- Um serviço tomado não enche mais as filas dos outros além do valor do manifesto, e a ameaça K6 passa a ter o controle que o modelo descreve.
- Um limite baixo demais aparece como `QuotaExceeded` numa chamada comum, que cada cliente trata como já trata a falta de memória.
- A `Ipc.tla` não muda: o envio barrado sai antes da primeira transição.
- A troca de mensagens por anéis (rede, disco, vídeo) não conta, porque não passa por IPC. Ela segue limitada pelo tamanho dos anéis.
- O item 7 da ADR 0035 fica substituído por esta.
