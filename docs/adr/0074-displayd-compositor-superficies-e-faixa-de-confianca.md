# ADR 0074: `displayd`: compositor, superfícies por capability e a Faixa de Confiança

- Status: aceita (aprovada pelo Eduardo em 2026-12-22)
- Data: 2026-12-22
- Origem: backlog do M7, T-701 (SDD v1.0, seções 11.1, 11.2 e 13; linha "Spoofing de interface" de 13.2)
- Relaciona-se com: ADR 0001 (microkernel), 0023 (HUD Spec), 0036 (anéis SPSC), 0041 (Cockpit), 0047 (`DisplayDevice`), 0064 (`InputDevice`), 0075 (`gpu-hal` e `forge`)

## Contexto

A ADR 0041 põe o `displayd` entre os clientes e o `gpu-hal`, e diz que só ele desenha a Faixa de Confiança. A ADR 0047 dá a ele, e a mais ninguém, a capability do `DisplayDevice`. O SDD fixa o protocolo de janelas: "clientes entregam buffers em `MemoryObject` com fences; o compositor nunca lê memória do cliente fora deles" (11.1). E põe o `displayd` na base de confiança (13): tudo o que roda nele é TCB, então o que ele faz tem de ser pouco.

Falta dizer como um cliente ganha e entrega uma superfície, como a composição garante que nenhum cliente cobre ou imita a Faixa, quem pode pedir uma confirmação nela e como a entrada chega ao cliente certo.

## Decisão

1. **O que o `displayd` faz, e só isso.** Compõe superfícies, desenha a Faixa de Confiança, roteia a entrada e cadencia os quadros. Não interpreta HUD Spec, markdown, imagens nem nada que venha da IA: isso fica no `cockpit`, que não é TCB (ADR 0023). O único texto que o `displayd` desenha é o da Faixa, com a fonte do sistema da imagem assinada (ADR 0075).
2. **Superfície por capability.** Um processo só fala com o `displayd` se o manifesto dele tem `svc:optimus.display.Surface@1`; sem isso, nem endpoint ele recebe. O cliente cria o `MemoryObject` da superfície na própria cota e o entrega por `create_surface(buffer, largura, altura, stride, papel)`, com direitos `MAP|READ`, sem `WRITE`: o `displayd` lê e nunca escreve na memória do cliente. Tamanho máximo de 4096 × 4096; formato da ADR 0075.
3. **Fences por `Notification`.** `present(superfície, danos)` entrega até 16 retângulos de dano. A partir daí o buffer é do `displayd` até ele sinalizar o bit de liberação na `Notification` do cliente; o mesmo objeto leva o bit de "próximo quadro". Se o cliente escrever antes da liberação, o pior que acontece é um quadro rasgado dele mesmo: o conteúdo de uma superfície é sempre tratado como pixels não confiáveis, que só caem no retângulo dela. O perfil Lite usa um buffer por superfície (dois buffers de 1080p já gastam 16 MiB dos 24 MiB do item 7 da ADR 0041); duplo buffer fica para o Básico em diante.
4. **Papéis e camadas.** Na v1 há uma saída de vídeo e três camadas fixas, de baixo para cima: `shell` (só o `cockpit`, conferido pelo nome do serviço no manifesto), `app` (tela cheia do modo Foco) e `overlay` (mini-HUD do `cockpit` sobre o app). Não há janela livre nem posição escolhida pelo cliente: o `displayd` decide onde cada camada fica. Multi-monitor fica para depois, HDR para depois da v1 (SDD 11.1).
5. **Faixa de Confiança.** Uma faixa de 28 px (vezes a escala da interface) no topo da tela, em todos os modos, inclusive Foco e Resgate. A área dos clientes é a tela menos a faixa: a composição recorta toda superfície fora dela antes de copiar, então nenhum pixel de cliente chega lá, em qualquer camada. A faixa é desenhada por último, a cada quadro em que muda. Em repouso ela mostra a hora, o estado de segurança e o indicador de nuvem (ADR 0041, item 9).
6. **Quem pede à Faixa.** A interface `optimus.display.Trusted@1` só vai a serviços que a listam no manifesto (o `ai-exec`, o `authd` e o `policyd`, quando existirem; no M7, um serviço de teste). `confirm(tipo, resumo)` devolve um número de pedido na hora, sem prender o `displayd`; a resposta chega pela `Notification` do pedinte e se lê com `result(pedido)`. Tipos: confirmação R3, senha e alerta. A faixa mostra, em texto que o pedinte não controla, o nome do serviço que pediu (pelo badge, via `svcmgr`), e o `resumo` (até 160 caracteres) vem logo abaixo, marcado como texto do pedinte. A senha digitada nunca passa por cliente: ela vai do `displayd` direto ao pedinte, que é quem a confere.
7. **Confirmação captura a tela e a entrada.** Enquanto há pedido aberto, a faixa se expande, o `displayd` escurece todas as camadas por cima e nenhum evento de teclado ou ponteiro vai a cliente. A resposta só vale por tecla ou clique dentro da faixa, nunca por evento sintético.
8. **Entrada.** O `displayd` é o único cliente do `inputd`. Cada cliente com superfície cria um anel de eventos (quem consome cria, ADR 0036) e o entrega em `attach_input`; o `displayd` escreve só no anel do cliente com foco. O foco muda por ação do usuário ou do `cockpit` (papel `shell`), nunca por pedido de um app. A sequência de atenção segura Super+Esc é reconhecida pelo `inputd`, vai ao `displayd` marcada e nunca é entregue a cliente: ela abre a tela de bloqueio ou o pedido de confirmação real (SDD 11.2).
9. **Cadência.** O `virtio-gpu` não tem vsync. O `displayd` compõe por `Timer` a 30 fps no Lite (perfil lido na partida) e só os retângulos com dano; sem dano, não compõe nem chama `present` no dispositivo.
10. **Morte e reinício.** O `displayd` tem `restart = "always"`. Se ele morre, os clientes recebem `PeerClosed`, reconectam pelo `svcmgr` e refazem superfícies e anéis (modelo da ADR 0067, item 5). Pedidos à Faixa em aberto valem como recusados; o pedinte pergunta de novo. Se um cliente morre, o `displayd` larga as superfícies e o anel dele na volta seguinte do laço.
11. **Laço e limites.** Uma thread (`max_threads = 1`), laço de eventos como os drivers (ADR 0060). No máximo 8 clientes e 4 superfícies por cliente na v1; pedido além disso dá `Limit`.

## Alternativas consideradas

- **O cliente desenha no buffer do dispositivo e o `displayd` só recorta:** menos uma cópia, mas o cliente ganharia `WRITE` na memória que vai à tela e poderia escrever na faixa. Rejeitada; contraria 11.2.
- **Compositor no kernel:** rejeitada pela ADR 0001.
- **Faixa recolhível no modo Foco:** daria a tela inteira ao app, mas um app em tela cheia poderia desenhar uma faixa falsa no lugar dela. Rejeitada: a faixa fica sempre.
- **`confirm` síncrono, com a resposta no retorno:** prenderia o `displayd`, que é de uma thread só, até o usuário responder. Rejeitada.
- **Janelas livres desde já:** o SDD só pede o `cockpit` e o Foco na v1; janelas livres trazem sobreposição entre apps e mais regras de foco. Ficam para ADR própria quando houver apps.

## Consequências

- O `idl/optimus/` ganha `surface.oidl` (`Surface@1`) e `trusted.oidl` (`Trusted@1`) na T-713 e na T-714.
- O `inputd` passa a marcar Super+Esc e a ter um só consumidor, o `displayd` (T-715).
- Um app ainda pode desenhar, dentro da própria área, algo parecido com a faixa. A defesa é que a faixa real só existe no topo, onde nenhum cliente desenha, e o Super+Esc. Um selo pessoal na faixa (imagem ou palavra escolhida no primeiro boot) fortalece isso, mas depende do `authd` e fica para ADR própria.
- O orçamento de 24 MiB do Lite vale para `displayd` mais `cockpit` (T-743 mede).
- Qualquer mudança no que está acima exige ADR nova.

## Decisões aprovadas

1. O `displayd` não interpreta conteúdo de IA; só compõe, desenha a faixa, roteia entrada e cadencia.
2. Superfícies por `MemoryObject` do cliente com `MAP|READ`, fences por `Notification`, um buffer por superfície no Lite.
3. Faixa de 28 px fixa no topo, em todos os modos, sem pixel de cliente.
4. Pedidos à faixa por `Trusted@1`, assíncronos, com o nome do pedinte mostrado pelo próprio `displayd`.

## Notas de implementação (T-713, 2026-12-22)

- Contrato em `idl/optimus/surface.oidl`. `present` leva a contagem e 16 campos de dano soltos porque o `oidlc` ainda não aceita `vec` em parâmetro. `attach_input` entra com a T-715.
- `shell` e `overlay` são só do serviço `cockpit` (nome conferido no `svcmgr`). `shell` e `app` ficam no canto superior esquerdo da área dos clientes e `overlay` no canto inferior direito.
- O vídeo só é ligado no primeiro pedido de um cliente. O `virtio-gpu` tem um modo só, de 640x480 (era 64x64 até a T-714 precisar de texto na Faixa); a lista de páginas do `ATTACH_BACKING` vai em descritores à parte.
- Pendência do item 10: o `displayd` só percebe a morte de um cliente quando o mesmo serviço volta com geração nova (o modelo da ADR 0072). Soltar na volta seguinte do laço espera um mecanismo do `svcmgr` ou do kernel (o mesmo da T-736).
- Corrigido na T-737 (ADR 0079): um cliente podia entregar um `MemoryObject` `LAZY` sem páginas só com `MAP|READ`, e a leitura derrubava o `displayd`. O `vm_map` agora recusa esse objeto e o cliente recebe `BadBuffer`; vale também para os outros servidores que mapeiam memória de cliente.
- A faixa é uma cor lisa até a T-714. O heap do kernel passou a 68 MiB e a cota do `svcmgr` a 36 MiB para caber o serviço.

## Notas de implementação (T-714, 2026-12-22)

- Contrato em `idl/optimus/trusted.oidl`. O `result(pedido)` do item 6 chama-se `answer`, porque `result` é palavra reservada do OIDL, e a senha sai por um método próprio, `password`, uma vez só. A `Notification` do pedinte leva o bit 0 quando há resposta.
- `Trusted@1.1` (T-835) ganha `withdraw`, que encerra todos os pedidos de um tipo de quem chama, e só dele. É para quem desistiu de esperar um `confirm` e não sabe o número do pedido que abriu.
- O nome do pedinte vem do `svcmgr`. O resumo aparece numa caixa, sob o aviso de que o texto é do serviço; caracteres de controle e invisíveis (inclusive os de direção) viram um sinal visível. Pedido que não cabe inteiro na tela é recusado (`NoDisplay`): a faixa nunca mostra um resumo cortado.
- Uma resposta só vale por tecla ou clique novos, dados pelo menos 700 ms depois de o quadro com aquele pedido sair. Enter ou Esc de quem já digitava, repetição de tecla presa e botão do mouse preso não respondem.
- Pedidos são mostrados um por vez, na ordem de chegada: até 8 no total e 2 por serviço.
- Uma thread não espera em dois endpoints. O laço bloqueia no `Surface` por até um quadro e sonda o `Trusted` antes de cada espera, o modelo da ADR 0060.
- A senha é digitada em ABNT2 e aceita só ASCII imprimível, até 64 caracteres, até haver escolha de teclado.
- Em repouso, a hora é UTC, lida do RTC no boot; o fuso e a hora sincronizada esperam uma fonte local. "Nuvem desligada" é texto fixo enquanto não houver nuvem.
- A escala da interface (item 5) ainda é 1.
- Com pedido aberto, o `displayd` sonda o `inputd` mesmo sem anel de cliente e entrega tudo à faixa. O que foi digitado antes de a sondagem começar é descartado, e a hora de cada evento é a última em que a fila estava vazia: um `displayd` atrasado não faz valer uma tecla dada antes de o pedido aparecer. Sem cursor desenhado (T-715), a resposta prática é pelo teclado. O cenário `cargo xtask test display` confere a faixa pixel a pixel, com um app em tela cheia por baixo, e confirma o pedido com Enter.

## Notas de implementação (T-715, 2026-12-22)

- `Surface@1.1`: `attach_input(ring, signal)` entrega o anel que o cliente consome (registros em `oinput::client`, bit 2 na `Notification`) e `focus(role)`, só do `cockpit`, dá o foco à superfície visível mais alta da camada. O clique também muda o foco; sem escolha, ele é da camada `shell`.
- O ponteiro chega ao cliente em pixels da superfície; o aperto que começa nela leva o arrasto e a soltura mesmo fora. O `displayd` ainda não desenha cursor.
- O `inputd` (`Sink@1.1`) só atende `poll` do serviço `displayd` (nome conferido no `svcmgr`). Super+Esc vai a ele como marca própria, na frente da fila; o Esc some, e as teclas Super nunca vão a cliente. Por ora o `displayd` só registra a sequência: a tela de bloqueio e o pedido de confirmação ficam com a Faixa.
- Ao ligar no `inputd`, o `displayd` descarta o que foi digitado antes de haver anel.
- A captura pela Faixa é `Router::set_capture`, que devolve o evento como `Routed::Strip`.

## Notas de implementação (T-741, 2026-12-22)

- `cargo xtask test caos-display` mata o `displayd` com dois clientes compostos (`surfcli-c`), que voltam ao novo e refazem as superfícies em outras cores; a captura confere o quadro novo.
- Sobre o item 10: só o pedido em voo na hora da queda volta com `PeerClosed`. O pedido seguinte volta com `InvalidHandle`, porque o `svcmgr` revoga as cópias do endpoint da instância morta. O cliente trata os dois como queda.

## Notas de implementação (T-745, 2026-12-23)

- O cursor é uma seta de 12x19 (`displayd::cursor`), desenhada pelo compositor sobre as camadas dos clientes e **antes** da Faixa: onde os dois se encontram, a faixa passa por cima. A ordem do item 5 não muda e nenhum pixel do cursor cai nela, em repouso ou com pedido aberto.
- Como a seta some sobre a faixa, a própria faixa destaca com um aro o botão sob o ponteiro, para o clique do item 7 não ser às cegas.
- O cursor aparece no primeiro evento do mouse e some quando ninguém recebe a entrada (o `inputd` não é sondado). Clientes não o movem, trocam nem escondem.
