# ADR 0079: `vm_map` só aceita objeto `LAZY` com consentimento de quem mapeia

- Status: proposta
- Data: 2026-12-22
- Origem: pendência de segurança da ADR 0074 (T-713); backlog do M7, T-737
- Relaciona-se com: ADR 0036 (anéis SPSC), 0038 (`MemoryObject` `LAZY`, `mem_op`, `RAW`), 0044 (`dma_map`, que já recusa `LAZY`), 0056 (`storaged`), 0070 (`tlsd`), 0074 (`displayd`)

## Contexto

Um `MemoryObject` `LAZY` nasce sem frames, e quem tem `EVICT` pode tirar páginas dele a qualquer momento (ADR 0038). O `vm_map` aceita o objeto mesmo assim e deixa sem tradução as páginas ausentes. Quem as lê falta. Isso serve a quem criou o objeto e tem o `memd` como tratador, mas não a um servidor que mapeia memória de um cliente: ele falta no lugar do cliente e é encerrado.

**Reproduzido em 2026-12-22**, no cenário `cargo xtask test display`. O `surfcli-a` criou um objeto `LAZY` de uma página, entregou uma cópia só com `MAP|READ` em `create_surface` e chamou `present`. As duas chamadas deram `Ok`, e o `displayd` morreu ao compor:

```text
surfcli: lazy: create_surface = Ok(Ok(3))
surfcli: lazy: present = Some(Ok(()))
okernel: thread 0xffffdf745f8b7410 encerrada por #PF (falta de página): rip 0x217907, endereço 0x3110000003, erro 0x4; sem endpoint de exceções
svcmgr: displayd morreu (Failed); volta em 100 ms
```

O endereço é o da superfície do cliente. O ataque só pede a capability `Surface@1` e pouca cota. Pela regra do `svcmgr`, mais de 5 falhas em 1 minuto deixam o serviço em `Failed`; repetir o ataque tiraria do ar a tela e a Faixa de Confiança (lido no código do supervisor, não testado).

O mesmo vale, por leitura do código, para quem abre um anel criado pelo cliente: `ring::Producer::open` lê o cabeçalho logo depois de mapear. É o caso do `netd`, do `storaged` (que também mapeia a área de dados), do `tlsd` e dos drivers virtio. O `logd` não entra: o anel dele vem do kernel.

O servidor não consegue se defender com o que existe hoje:

- `cap_info` devolve tipo, direitos e badge. O `EVICT` denunciaria um objeto `LAZY`, mas o cliente entrega uma cópia sem ele, como na reprodução.
- `mem_op` com `COMMIT` exige `WRITE`, que o `displayd` não recebe. Onde há `WRITE` (anéis), publicar as páginas antes de usar não basta, porque o cliente guarda `EVICT` e pode ocultá-las depois.

Só objetos `LAZY` têm esse problema. Num objeto comum os frames vivem enquanto houver mapeamento, e `HIDE` e `DECOMMIT` são recusados.

## Decisão

1. **Flag nova `kabi::vm::LAZY = 1 << 3` no `vm_map`.** Quer dizer "aceito que páginas desta região estejam ausentes ou sumam". `ALL_FLAGS` passa a incluí-la.
2. **Sem a flag, `vm_map` de um objeto `LAZY` dá `NotSupported`**, o mesmo erro do `dma_map`. Vale para qualquer conjunto de direitos, inclusive com `EVICT`: quem decide é quem mapeia, não quem entrega. Nada é cobrado nem mapeado.
3. **`RAW` já é consentimento.** A visão crua só existe para objetos `LAZY` e só o `memd` a pede, então `RAW` dispensa a flag.
4. **Num objeto que não é `LAZY`, a flag não tem efeito.** O `vm_protect` a recusa com `InvalidArgument`, como já faz com `RAW`.
5. **O padrão do `ostd` é o seguro.** `Mapping::new`, `Mapping::new_at` e os anéis não passam a flag. Um servidor fica protegido sem mudar uma linha: o `displayd` responde `BadBuffer`, e os que abrem anéis recusam o pedido pelo caminho de erro que já têm.
6. **Quem usa `LAZY` de propósito passa a flag:** `memd::cache::LazySlots` e os testes do paginador no `utest` e no kernel. Nenhum protocolo atual entrega objeto `LAZY` a outro processo para mapeamento comum.

A verificação basta no `vm_map` porque ser `LAZY` é fixo desde a criação do objeto. Não há syscall, direito nem tipo de objeto novo, e o caminho rápido do IPC não muda.

## Alternativas consideradas

- **Exigir `EVICT` para mapear `LAZY`:** sem ABI nova, mas quem escolhe os direitos da cópia é o atacante. Bastaria entregá-la com `EVICT`. Rejeitada.
- **Recusar sempre `LAZY` no `vm_map`:** quebra a memória gerenciada da ADR 0038, em que o dono mapeia o próprio objeto. Rejeitada.
- **`cap_info` dizer se o objeto é `LAZY`:** também muda a ABI, e deixa cada servidor, atual e futuro, obrigado a lembrar da conferência. O padrão continuaria inseguro. Rejeitada.
- **Tratador de faltas em cada servidor, que mapeia uma página zerada:** exige uma segunda thread em serviços de uma só (ADR 0060, ADR 0074, item 11) e mais código na base de confiança. Rejeitada.
- **Copiar a memória do cliente por uma syscall que devolve erro:** desfaz a leitura direta dos anéis e das superfícies e gasta uma das 34 syscalls da ABI v1. Rejeitada.

## Consequências

- Muda o comportamento aprovado na ADR 0038, item 1: `vm_map` de `LAZY` sem a flag deixa de funcionar. Todos os chamadores estão neste repositório e mudam no mesmo PR. A 6.4 e a 14.2 do SDD recebem a flag.
- Aplicações que quiserem dividir memória gerenciada com outro processo precisam que ele aceite com a flag.
- **Não cobre** o `memd` lendo pela visão `RAW` um objeto que o cliente esvazia ao mesmo tempo com `DECOMMIT`. Hoje isso não é alcançável, porque o `manage` remoto ainda não existe (`services/memd/src/main.rs`). A tarefa que o criar precisa resolver essa corrida.

## Implementação (T-737, depois da aprovação)

Um PR, Opus/high: `kabi`, `okernel` (`vm.rs`, `vm/aspace.rs`), `ostd::vm`, `memd::cache`, e os testes:

- kernel: `LAZY` sem a flag dá `NotSupported` com e sem `EVICT`, sem gastar cota; com a flag ou `RAW`, funciona como hoje; `vm_protect` recusa a flag;
- `utest`: `ring::Producer::open` num objeto `LAZY` devolve erro e o processo segue vivo;
- `cargo xtask test display`: o `surfcli-a` entrega o objeto `LAZY` da reprodução, recebe `BadBuffer`, e a composição dos dois clientes sai como antes.

## Decisão pedida ao Eduardo

1. Aceitar a flag `vm::LAZY` (bit 3) e a recusa por padrão no `vm_map`.
