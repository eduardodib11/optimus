# ADR 0095: Fonte de hora do sistema: RTC conferido agora, NTS depois

- Status: proposta (espera a aprovação do Eduardo)
- Data: 2026-12-26
- Origem: T-886, achada na T-852 (SDD v1.0, seções 7.3 e 10.3; linha N9 do modelo de ameaças)
- Relaciona-se com: ADR 0037 (`timed`), 0070 (item 9), 0071 (item 4), 0076 (`tlsd` e `netd` sem chamada de volta), 0090 (`fetchd`)

## Contexto

O `tlsd` só valida uma cadeia de certificados com a hora sincronizada (ADR 0070, item 9), e nada no sistema sincroniza a hora. Conferido no código em 2026-12-26:

- **O serviço `timed` não tem como receber um ajuste.** A biblioteca dele tem `Clock::set`, com testes, mas o `main.rs` só atende `now()`. A interface `Admin@1` da ADR 0037 não existe no contrato nem no manifesto. `synced` é sempre falso.
- **O `tlsd` recusa toda conexão sem `pin`** com `ClockUnsynced` (`services/tlsd/src/service.rs`, `wall_secs`). Com `pin` a hora não conta. Por isso o `web.fetch` só funciona no cenário de teste, que fixa o certificado, e um servidor de DNS seguro configurado só por nome também não conecta.
- **O `netd` já usa a hora do RTC sem sincronização** nas validades do DNSSEC (`services/netd/src/servico.rs`, `ask_clock`). Sem hora nenhuma, ele não resolve nomes.

O SDD manda sincronizar por NTS (NTP autenticado, RFC 8915). O NTS não resolve sozinho: ele começa por uma conexão TLS, que confere um certificado, que precisa da hora. A RFC trata disso na seção 8.5 e diz que validar sempre com rigor serve a sistemas com relógio a bateria ou que possam pedir a hora ao usuário. Falta então decidir se a hora do RTC serve para validar certificados.

**O que protege quem.** Um atacante na rede não altera o RTC. Quem altera precisa do firmware, da máquina na mão, ou de um driver com as portas do relógio (o `rtcd`). Para tirar proveito, ele ainda precisa da chave privada de um certificado vencido e de estar no caminho da conexão. O defeito comum é outro: bateria gasta, que volta o relógio anos, ou RTC em hora local, que erra algumas horas.

## Decisão

### Etapa 1: a hora do RTC, conferida, vale para TLS (M8)

1. **Piso.** O `timed` recusa a hora do boot anterior à data da imagem menos 24 h. A data é a do commit de que a imagem saiu, gravada pelo `xtask`, para o build continuar reproduzível. A folga de 24 h cobre um RTC em hora local. Abaixo do piso, `now()` responde `Unavailable`, como já faz sem RTC, e o log diz o motivo.
2. **O `tlsd` aceita qualquer hora que o `timed` entregue**, sincronizada ou não. Só `Unavailable` dá `ClockUnsynced`, também no enlace do DNS seguro. Isto muda o item 9 da ADR 0070 e o item 4 da 0071: "hora confiável" passa a ser "hora acima do piso". A validação continua inteira: certificado vencido ou ainda não válido é recusado.
3. **`synced` continua dizendo a verdade:** falso até um ajuste autorizado. Quem precisar de mais do que o RTC, como o futuro `updated`, exige `synced` na ADR dele.
4. **O `netd` não muda.** Com o RTC abaixo do piso ele deixa de resolver nomes. Hoje o efeito já é esse: com a hora no passado, a assinatura da raiz ainda não vale e toda resposta é recusada.
5. **Nenhum contrato muda.**

### Etapa 2: NTS, desligado até alguém escolher o servidor

6. **Processo novo `ntsd`**, cliente do `tlsd`, do `netd` e do `timed`. O SDD põe o NTS no `timed`, mas o `tlsd` e o `netd` chamam o `timed`, e cada um tem uma thread: se o `timed` chamasse de volta, os dois poderiam se esperar para sempre (o problema da ADR 0076). Além disso, quem lê pacotes da rede não fica no processo que guarda a hora. O `timed` continua sem chamar ninguém.
7. **Servidor e padrão de fábrica.** A entrada `ntsd.nts` do bootfs diz o servidor. Sem ela, o `ntsd` não conecta a lugar nenhum: consultar a hora de um terceiro é uso de rede externa, que o SDD quer opcional e visível. A escolha no primeiro boot vai para o M10, junto com a do DNS (ADR 0090, item 10). A regra `nts=upstream` do `NetAccess` só permite esse servidor, como a `dns=upstream` faz com o `tlsd`.
8. **O certificado do servidor de hora é validado com rigor**, com a hora do RTC acima do piso. Uma máquina com o relógio abaixo do piso não sincroniza sozinha: é preciso acertar a hora no firmware ou usar `pin` no `ntsd.nts`.
9. **`Admin@1`** passa a existir como na ADR 0037, num endpoint à parte, só para o `ntsd`. O próprio `timed` limita o que aceita dele: nunca abaixo do piso e nunca a mais de 24 h da hora que o RTC daria, somando todos os ajustes. Assim um `ntsd` tomado não leva o relógio para longe. Diferença maior é recusada e registrada.
10. **O que a etapa 2 pede de novo:** ALPN e exportação de chaves no `lib/otls`, AES-SIV-CMAC-256 no `optcrypt` com o rito da ADR 0053, o cliente NTPv4 com fuzz, e a Faixa e o Cockpit lendo a hora do `timed` (hoje os dois usam a do boot direto).

### O que fica fora

Gravar o RTC, guardar a última hora conhecida em disco, acertar a hora pela interface (M10, com a configuração inicial) e fuso do usuário.

## Alternativas consideradas

- **Só NTS, sem aceitar o RTC.** É a leitura literal da ADR 0070, mas trava na primeira conexão: o servidor de hora teria de ser fixado por `pin`, e a conexão quebraria quando ele trocasse de chave. Também deixaria o HTTPS dependente de um servidor externo. Rejeitada.
- **Só RTC, sem NTS.** Resolve o `web.fetch`, mas deixa sem correção um relógio que atrasa e desvia do SDD. É o estado entre as duas etapas, não o destino.
- **Marcar `synced` com a hora do RTC.** Muda menos código, mas o painel diria "relógio certo" sem ninguém ter conferido. Rejeitada.
- **NTP sem autenticação.** Qualquer um no caminho escolheria a hora, que é a ameaça N9. Rejeitada.
- **Cabeçalho `Date` de um servidor HTTPS.** Tem o mesmo problema de partida do NTS e não é feito para isso. Rejeitada.
- **Roughtime (RFC 10049).** Foi feito para clientes sem noção da hora e usa Ed25519, que o `optcrypt` já tem. É experimental e o SDD pede NTS. Pode voltar, com ADR própria, para a máquina de bateria gasta.
- **NTS dentro do `timed`, como no SDD.** Rejeitada pelo item 6.

## Consequências

- A etapa 1 é pequena: `timed`, `tlsd`, `xtask` e testes. Ela tira o `ClockUnsynced` do caminho do `web.fetch`.
- **A etapa 1 não basta para abrir qualquer página.** A imagem de sempre também não traz servidor de DNS (`netd.dns`), e sem ele nenhum nome resolve (ADR 0076, item 7). O TLS ainda só aceita servidores com a troca de chaves híbrida (ADR 0070, item 4) e cadeias sem P-384 (ADR 0071, item 1).
- Aceitamos um risco: quem atrasar o RTC, sem passar do piso, faz valer um certificado que venceu depois da data da imagem. Quanto mais velha a imagem, maior essa janela. O NTS a reduz quando está ligado.
- Um RTC adiantado não é notado pelo piso. O efeito é recusar certificados e assinaturas bons, não aceitar ruins, salvo os que ainda não começaram a valer.
- Numa máquina com o RTC em hora local, um certificado emitido há poucas horas pode ser recusado até o NTS corrigir.
- Com a aprovação, as ADRs 0037, 0070 e 0071 ganham uma nota que aponta para esta.
- Qualquer mudança no que está acima exige ADR nova.

## Decisões para o Eduardo

1. A hora do RTC acima do piso vale para validar certificados (itens 1 e 2). Afrouxa a ADR 0070.
2. O NTS vem depois, num processo próprio e desligado até haver servidor escolhido (itens 6 e 7). Desvia da seção 7.3 do SDD só no lugar do código.
