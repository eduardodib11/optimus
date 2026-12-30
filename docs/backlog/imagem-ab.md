# Backlog da imagem A/B (T-530, T-550 a T-563)

Fonte: ADR 0057, SDD v1.0 (seções 5, 9 e 18) e ADR 0015. Pedido do Eduardo em 2026-12-30, entre o M8 e o M9. O M9 continua parado.

Estado: **aprovado** com a ADR 0057, pelo Eduardo, em 2026-12-30.

## O que entrega

Numa VM com o disco completo:

1. O usuário pede a atualização no Cockpit, diz sim na Faixa e reinicia na versão nova.
2. Uma imagem que não sobe volta sozinha à anterior.
3. Uma queda de energia em qualquer ponto da instalação deixa o sistema em uso intacto.
4. Uma imagem adulterada, sem as duas assinaturas ou com contador de segurança menor não parte.
5. Com os dois slots ruins, abre o resgate.

## Regras

- Alvo de até 400 linhas por PR; as tarefas com "2 PRs" já nascem divididas.
- `optboot`, kernel, `svcmgr`, `storaged` e `updated` são TCB: revisão do responsável de segurança (SDD 17.2).
- Todo parser novo (manifesto `.osi`, registro da partição `boot`) nasce com alvo de fuzz.
- Os cenários de hoje seguem com a imagem de desenvolvimento e têm de continuar verdes.

## Tarefas

| Tarefa | O que faz | Aceite | Modelo | Depende de |
|---|---|---|---|---|
| T-550 | TLA+ da troca de slot, com corte de energia | TLC sem erro: o slot em uso nunca é escrito, há sempre um slot que parte se havia um confirmado, o contador nunca desce; as mutações acusam | Opus/high | ADR |
| T-551 | ML-DSA-65 na `optcrypt`: só verificar na imagem, assinar no host | vetores do NIST (`sigVer`) e do Wycheproof; fuzz da assinatura | Opus/high | ADR |
| T-552 | `lib/osi` (manifesto e assinaturas) e `xtask`: gera o `.osi` e o disco completo com ESP. 2 PRs | ida e volta no host; imagem igual em dois builds; fuzz | Sonnet/medium | T-551 |
| T-553 | `optboot`: acha o disco, confere e carrega o slot. 2 PRs | parte de `sys-a` no QEMU; um bit trocado no manifesto, no kernel ou no bootfs é recusado | Opus/high | T-552 |
| T-554 | `optboot`: estado, três falhas, troca, contador e `rescue` | boots seguidos no QEMU com a mesma memória da UEFI: três falhas trocam de slot; contador menor é recusado | Opus/high | T-550, T-553, T-555 |
| T-555 | Kernel: `BootInfo` 2, `sys_info` de boot, `kernel:boot`, prazo de prova e boot sem fim | boot de prova sem confirmação reinicia no prazo; confirmado, a máquina passa dos limites de hoje | Opus/high | ADR |
| T-556 | `storaged`: partição `boot` e escrita só do `updated`, só no slot livre | slot em uso recusado até para o `updated`; outro serviço recusado nos dois | Sonnet/high | T-555 |
| T-557 | `updated` e os métodos do `svcmgr`: instalar, confirmar, voltar e reiniciar. 2 PRs | instala `B` a partir de `A` e parte nele; 200 cortes sorteados na instalação sem perder o slot em uso | Sonnet/high | T-554, T-556 |
| T-558 | Cartão "Sistema" no Cockpit e perguntas na Faixa | captura conferida; sem o sim na Faixa nada é gravado; o catálogo da IA não tem ferramenta de atualização | Sonnet/medium | T-557 |
| T-559 | `sysfs` e `svcmgr` partindo serviço do volume do sistema. 2 PRs | um serviço parte do volume; binário trocado é recusado; caos com `sysfs` morto | Sonnet/high | T-553 |
| T-560 | Leva os serviços para o volume do sistema e mede | tamanho do bootfs, RAM livre no Lite, tempo de boot e reinício em KVM, antes e depois | Sonnet/medium | T-557, T-559 |
| T-561 | `rescue` mínimo | os dois slots ruins abrem o resgate na tela; ele volta ao outro slot | Sonnet/high | T-557 |
| T-562 | `cargo xtask test ab`, dentro do `all` | os cinco casos do começo deste arquivo | Sonnet/medium | T-558, T-560, T-561 |
| T-563 | Modelo de ameaças e relatório de aceite | ameaças P1 a P3 e pergunta 8 atualizadas; `docs/aceite/imagem-ab.md` | Haiku/low | T-562 |

São 14 tarefas e cerca de 18 PRs.

## Ondas

1. T-550, T-551 e T-555 em paralelo.
2. T-552 e T-556.
3. T-553, depois T-554 e T-557. **Ao fim desta onda a troca e a volta automática já funcionam**, com o sistema inteiro ainda no bootfs. Dá para parar aqui.
4. T-558, T-559 e T-561.
5. T-560, T-562 e T-563.
