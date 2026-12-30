# Pendências do M0 ao M8 (T-901 a T-927)

Fonte: relatórios em `docs/aceite/`, backlogs `docs/backlog/m3.md` a `m8.md`, ADRs, modelo de ameaças e SDD v1.0 (seções 6, 15, 18 e 20). Pedido do Eduardo em 2026-12-30. Conferido contra a `origin/main` em `e9db250`, por leitura do código e dos documentos; nada foi reexecutado.

Fora daqui: a imagem A/B (T-530, ADR 0057), que já tem trabalho próprio, e o M9, que só começa quando o Eduardo pedir.

Modelos pela regra de economia: H = Haiku 5.5 (low), S = Sonnet 5.6 (medium), S+ = Sonnet 5.6 (high), O = Opus 5.6 (high). "ADR" marca a tarefa que começa por uma ADR, aprovada antes do código.

## Infraestrutura (vai primeiro)

| Tarefa | O que e aceite | Origem | Modelo | ADR | Dep. |
|---|---|---|---|---|---|
| T-901 | Job `test` da CI levou de 132 a 150 min nas três últimas execuções verdes da `main`. Dividir em jobs paralelos, sem tirar cenário. Aceite: o job mais longo fica abaixo de 60 min. | Actions, `ci.yml` | S | não | nenhuma |
| T-902 | Rodar as provas Kani (`cargo xtask kani`) na CI, em PR que muda `kernel/okernel/src/cap/`. Aceite: job verde, e vermelho com uma prova quebrada de propósito. | SDD 20.3 (T-204), 18 | S | não | T-901 |
| T-903 | Medir as metas do SDD 15.2 e 15.3 que não têm medição: RAM em repouso, boot até a interface, tamanho do kernel e da imagem, latência de IRQ até o driver. Aceite: relatório em `docs/bench/` com cada meta dentro ou fora. | SDD 15 | S | não | nenhuma |

## Kernel e endurecimento

| Tarefa | O que e aceite | Origem | Modelo | ADR | Dep. |
|---|---|---|---|---|---|
| T-904 | IPC ida e volta em até 1 µs também no Intel Xeon 8370C (último medido: 1,03 a 1,06 µs). Aceite: medição em KVM dentro da meta, ou relatório com o custo por parte para o Eduardo decidir. | `aceite/m5.md`, `m7.md` | O | se mudar o caminho | nenhuma |
| T-905 | PCID, para a troca de `CR3` não descartar a TLB. Aceite: TLB shootdown correto com 2 e 4 CPUs e ganho medido em KVM. | SDD 6.4; `ksmp/tlb.rs` | O | sim | T-904 |
| T-906 | KPTI ativo só em CPU vulnerável a Meltdown. Aceite: ligado num modelo de CPU vulnerável, desligado nos demais, sem regressão onde fica desligado. | SDD 6.4, ameaça K8 | O | sim | T-905 |
| T-907 | ASLR de usuário (pilha, código e `mmap`) com 30 bits ou mais. Aceite: endereços mudam entre boots e `cargo xtask test all` verde. | SDD 6.5; ADR 0039, item 8 | O | sim | nenhuma |
| T-908 | Aplicar `max_threads` e `ipc_rate` do manifesto, hoje lidos e ignorados. Aceite: serviço que passa do limite é barrado. | SDD 14.4; ameaça K6 | O | sim | T-904 |
| T-909 | Remapeamento de interrupção no AMD-Vi (hoje só no VT-d). Aceite: MSI remapeada no boot com `amd-iommu`. | ADR 0044, item 6 | O | não | nenhuma |

## IA: desempenho e qualidade

| Tarefa | O que e aceite | Origem | Modelo | ADR | Dep. |
|---|---|---|---|---|---|
| T-910 | Calcular o prefixo em segundo plano depois de carregar o modelo (a primeira pergunta no Básico leva mais de 100 s). Aceite: a primeira pergunta, feita depois da carga, reaproveita o prefixo. | ADR 0084, item 10 | S+ | não | nenhuma |
| T-911 | Primeiro token no Básico em até 2 s, com prefixo reaproveitado (hoje 2,6 s). Aceite: `cargo xtask bench-ai --profile basic` dentro da meta, ou relatório da causa. | `aceite/m8.md` | S+ | se mudar o motor | T-910 |
| T-912 | Qualidade do 1B: voltar a 60 de 150 ou mais (hoje 54) sem mexer nas regras de segurança. Aceite: `cargo xtask qualidade`. | `aceite/m8.md` | S+ | não | nenhuma |
| T-913 | Qualidade do 350M (25 de 150, responde em texto em vez de planejar): mais comandos no roteador. Outro modelo pequeno pede ADR. Aceite: mais tarefas concluídas, sem regressão no 1B. | `aceite/m8.md` | S | se trocar modelo | T-912 |
| T-914 | O texto do leitor chega ao planejador quando o pedido precisa (hoje nunca chega). Aceite: "o que ele diz sobre o prazo?" é respondido; `test ataque` segue verde. | ADR 0085, item 7 e nota | O | sim | T-912 |
| T-915 | Medir o Granite 3B na suíte de qualidade. Aceite: números no relatório de qualidade. | `docs/bench/2026-12-27` | H | não | nenhuma |
| T-916 | Rodada noturna de qualidade em KVM, dentro do sistema. Aceite: execução agendada com relatório. | ADR 0088, item 4 | S | não | T-901 |

## Sistema e produto

| Tarefa | O que e aceite | Origem | Modelo | ADR | Dep. |
|---|---|---|---|---|---|
| T-917 | Gravar em `/data/policy` a regra proposta pela IA e o domínio confirmado, sempre com confirmação na Faixa. Aceite: valem depois do reinício. | ADRs 0086 (item 6) e 0090 (item 5) | S+ | não | nenhuma |
| T-918 | Contadores de taxa (`rate`) da OPL no `policyd`. Aceite: regra com `rate` passa a valer. | `policyd/src/user.rs` | S | não | T-917 |
| T-919 | O Cockpit guarda fixados, lista de desfazer e redução de movimento depois de reiniciar. Aceite: cenário que mata o `cockpit` e confere os três. | T-877, T-889 | S | não | nenhuma |
| T-920 | Sugestões da IA geradas pelo sistema (hoje só o `hudcli`, no teste). Aceite: sugestão do assistente aparece na barra no boot normal. | ADR 0091, item 9 | S | se criar contrato | T-919 |
| T-921 | `memd` avisa o `svcmgr` quando nega uma falta. Aceite: o aviso aparece no log do supervisor. | `memd/src/main.rs` | S | não | nenhuma |
| T-922 | `logd` grava o log em `/data/log` depois do volume desbloqueado. Aceite: linhas lidas depois do reinício. | `backlog/m3.md`, lacuna 17 | S | sim, curta | nenhuma |
| T-923 | Mostrar a chave de recuperação na tela, pelo caminho confiável (hoje só no console). Aceite: criação de volume sem console. | ADR 0083 | S+ | sim | nenhuma |
| T-924 | Tirar o limite de 756 montagens com escrita do OptFS. Aceite: volume passa do limite sem virar só leitura, e volume antigo monta. | ADR 0093 | O | sim | nenhuma |
| T-925 | NTS com o `ntsd` (etapa 2), desligado de fábrica. Aceite: hora sincronizada contra servidor de teste. Dividir em cripto, serviço e telas. | ADR 0095, item 10 | S+ | já descrita; confirmar com o Eduardo | nenhuma |

## Documentos e sobras

| Tarefa | O que e aceite | Origem | Modelo | ADR | Dep. |
|---|---|---|---|---|---|
| T-926 | Fechar as lacunas 3, 4, 7 e 8 do modelo de ameaças (janela de DMA antes da IOMMU, `optfs` comprometido, `authd`, anti-rollback). Aceite: cada uma com resposta ou tarefa futura. | `threat-model` | S | se mudar arquitetura | nenhuma |
| T-927 | Investigar a falha única do "Quadros do Cockpit em KVM" ("640x480 com 1 CPU: animou no Lite 1 acima de 0"). Aceite: causa escrita, e corrigida se for defeito. | CI do PR #403 | S | não | nenhuma |

### T-927: causa (2026-12-30)

A falha não era única: saiu em quatro execuções do PR #403 em 2026-12-27 (runs 52107623178, 52115550962, 52132260420 e 52140527617), todas juntadas a uma `main` anterior à T-893. Era defeito do gate, não do Cockpit: no Lite a atividade anima enquanto há pedido em curso (ADR 0091, item 3), a resposta "sem modelo" do pedido do cenário demora durante o boot, e o orçamento contava qualquer animação.

Corrigido pela T-893 (PR #416): o gate só conta a animação sem pedido em curso, e o teste `orcamentos_por_maquina` cobre o Lite ocupado e o Lite parado. A mensagem não voltou nas execuções do "Bench em KVM" feitas depois, consultadas até 2026-12-30. Nada a mudar no código.

## Ordem e paralelismo

- **Primeiro:** T-901, porque encurta todas as outras.
- **Onda 1, em paralelo:** T-901, T-903, T-904, T-907, T-909, T-910, T-912, T-915, T-917, T-919, T-921.
- **Filas que tocam os mesmos arquivos:** T-904 → T-905 → T-906; T-904 → T-908; T-910 → T-911; T-912 → T-913 e T-914; T-917 → T-918; T-919 → T-920.
- **Onda 2 e seguintes:** o resto, conforme as dependências chegam à `main`. T-922 a T-927 não bloqueiam ninguém.
- `xtask/src/main.rs` recebe cenários de várias tarefas: cada cenário num módulo próprio.

## Esperam o Eduardo (sem código)

- Aprovar o modelo de ameaças, que segue como "rascunho para revisão" desde o M0 (aceite da T-006).
- Aprovar ou rever a ADR 0049 (`IoPortRange` e IRQ legada), ainda marcada como "proposta" e já aplicada.
- Confirmar a etapa 2 da ADR 0095 antes da T-925.

## Não dá para resolver agora

| Item | Por quê | Quando |
|---|---|---|
| Desempenho em hardware real, AMX, 60 fps | não há máquina real nem GPU | M12 |
| Shadow stack (CET) | QEMU sob TCG não testa | M12 |
| Wi-Fi e drivers reais | ADR 0069, item 3 | M12 |
| Anti-rollback (`auditd` e imagem) | precisa de TPM | M10 |
| Assinatura híbrida de release, manifestos e Secure Boot | precisa da chave de release | M10 |
| Escolha do DNS, do NTS e do perfil no primeiro boot | vem com o login e a configuração inicial | M10 |
