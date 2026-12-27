# ADR 0078: SSE em processos de usuário por `asm!` no `arch/`

- Status: aceita (aprovada pelo Eduardo em 2026-12-22)
- Data: 2026-12-22
- Origem: backlog do M7, T-734 (AES-256-GCM na imagem); pendência da ADR 0025 (processos de usuário soft-float) e da ADR 0075, item 5 (SIMD do `forge`)
- Relaciona-se com: ADR 0002 (assembly só em `arch/`), 0021 (SIMD do `oie`), 0025 (alvos no Rust estável), 0053 (AES-NI na `optcrypt`, T-534), 0058 (troca de FPU sem trabalho redundante), 0070 (`tlsd`), 0075 (`forge`)

## Contexto

Os processos de usuário compilam para `x86_64-unknown-none`, que é soft-float (ADR 0025). Por isso o AES-256-GCM da T-534, escrito com intrinsics de `core::arch`, só roda nos testes do host: na imagem o módulo `optcrypt::arch::x86_64` nem compila, e o `tlsd` e o `keyd` ficam só com ChaCha20-Poly1305. O `forge` também espera SSE para o backend SIMD (ADR 0075, item 5).

O lado do kernel já está pronto. O `okernel` liga CR4.OSFXSR, CR4.OSXMMEXCPT e, com XSAVE, o XCR0 com x87, SSE, AVX e AVX-512 (`arch/x86_64/fpu.rs`). A troca de thread salva e carrega o estado de FPU/SIMD de forma ansiosa, por thread, e pula o trabalho quando os registradores estão no estado inicial (ADR 0058, item 1). O que falta é o compilador gerar instruções SSE no código de usuário.

Testes feitos com o rustc 1.97.0 fixado em `rust-toolchain.toml`, no alvo `x86_64-unknown-none`:

- Intrinsics com `#[target_feature(enable = "sse2,aes,pclmulqdq")]`: o LLVM aborta ("Do not know how to split the result of this operator!").
- Intrinsics só de SSE2 inteiro (`_mm_add_epi32`): compilam, mas o LLVM troca tudo por instruções escalares, sem nenhum XMM.
- `-C target-feature=+sse2,-soft-float`: o rustc avisa que desligar `soft-float` nesse alvo vai virar erro (issue rust-lang/rust#116344).
- `asm!` com `aesenc` e os registradores XMM declarados como `out("xmm0") _`: compila e gera o código esperado.
- Um binário `no_std` para `x86_64-unknown-linux-gnu`, ligado pelo `rust-lld` com `-nostdlib -static`, também funciona, desde que se defina um `rust_eh_personality` vazio (o `alloc` pré-compilado do alvo o referencia).

O `build-std`, que permitiria o alvo próprio `x86_64-optimus` do SDD, continua instável: é meta do projeto Rust para 2026 (RFCs 3874 e 3875), sem data de estabilização.

A medição da T-519 mostrou o preço de usar SIMD: a troca de FPU custa ≈ 145 ciclos no Intel e ≈ 370 no AMD. Ela só sai de graça enquanto o XINUSE da thread fica zerado, e ele fica zerado porque nenhum programa do sistema toca nos registradores XMM.

## Decisão

1. **O alvo não muda.** Todo processo de usuário continua em `x86_64-unknown-none`, soft-float. O compilador nunca gera SSE por conta própria, e o IPC dos processos que não usam SIMD continua com a troca barata da ADR 0058.

2. **SIMD só por `asm!` no `arch/` de crates listadas.** A ADR 0002 passa a permitir assembly, além dos caminhos de hoje, em `lib/optcrypt/src/arch/` e, quando o backend SIMD do `forge` chegar, em `lib/forge/src/arch/` (o PR dele acrescenta a linha e a entrada na `unsafe-allowlist.toml`). Toda crate nova com SIMD precisa de emenda a esta ADR. O `cargo xtask check` passa a recusar `asm!` e `global_asm!` fora dos caminhos permitidos.

3. **Regras de cada bloco `asm!`:**
   - todo registrador XMM que o bloco escreve vai declarado como saída descartada (`out("xmmN") _`);
   - dados entram e saem pela memória, por ponteiros em registradores gerais; nenhum valor fica num XMM entre dois blocos, então cada bloco faz uma operação inteira (expandir a chave, cifrar N blocos em CTR com o GHASH, compor uma linha de pixels);
   - `nostack` quando o bloco não usa a pilha;
   - na cripto, tempo constante: sem desvio nem endereço de memória que dependa de dado secreto;
   - cada bloco tem um comentário `// SAFETY:` que diz quais registradores usa, quais memórias lê e grava e qual CPUID o protege.

4. **Conjunto de instruções da v1:** SSE, SSE2, SSE3, SSSE3, SSE4.1, SSE4.2, AES-NI e PCLMULQDQ, todas de 128 bits e com a codificação legada. Fica de fora o que exige registrador ou estado maior: AVX, AVX2, AVX-512 e AMX (YMM, ZMM, máscaras `k`, tiles), x87 e SIMD de ponto flutuante. O MXCSR nunca é alterado. O `xtask check` recusa, nos blocos de usuário, nomes de registradores `ymm`, `zmm` e `k0` a `k7`, e as instruções `ldmxcsr`, `fxrstor` e `xsetbv`. AVX e seguintes entram com a ADR dos kernels do `oie` (ADR 0021), com medição do custo da área maior na troca.

5. **Detecção na partida.** Um módulo novo, `ostd::arch::cpu`, lê o CPUID uma vez e responde quais extensões existem. As envoltórias seguras só executam o bloco depois de conferir as extensões dele. Sem elas, ficam com o caminho de hoje: ChaCha20-Poly1305 na cripto, `forge` escalar. Os dois caminhos dão o mesmo resultado, e os testes conferem isso.

6. **Devolver o estado inicial no fim.** Ao fim de cada operação inteira (um registro TLS, um setor, um quadro), a envoltória chama `ostd::arch::simd_reset()`. Com XSAVE, é um `XRSTOR` em modo usuário, com x87 e SSE no RFBM, de uma área estática de 576 bytes alinhada a 64, com `XSTATE_BV` zerado e o MXCSR em 0x1f80. Sem XSAVE, é um `pxor` de cada XMM usado. Isso faz duas coisas:
   - apaga dos registradores a chave expandida e o texto em claro;
   - devolve o XINUSE a zero, e a troca de thread volta a pular o `XSAVEOPT` e o `XRSTOR` (ADR 0058, item 1) até o próximo bloco SIMD.

   Na cripto, a chamada é obrigatória. No `forge`, a T-734 mede o custo do `XRSTOR` contra a troca que ele evita, e o PR do SIMD do `forge` decide por essa medição.

7. **O kernel não muda.** A T-734 acrescenta só testes no `utest`, que rodam em TCG (`-cpu max`, que anuncia AES-NI e PCLMULQDQ) e em KVM:
   - duas threads do mesmo processo e dois processos, cada um com um padrão próprio de XMM0 a XMM15, alternando por IPC e por preempção, conferem o próprio estado a cada volta;
   - depois de `simd_reset`, o XINUSE de x87 e SSE volta a zero, o que deixa a troca no caminho sem `XSAVEOPT`; o teste confere com `XGETBV` e ECX = 1, que roda em modo usuário, e só vale em KVM, porque o TCG não reproduz o XINUSE como o hardware.

   **Nota (T-895, 2026-12-27).** Em KVM o bit do SSE no XINUSE pode voltar a ligar sem nenhum código do sistema rodar. Medido em 6 runners (Intel e AMD, KVM aninhado), com as interrupções desligadas e sem troca de thread: ele volta em 100 % das saídas da máquina virtual por `cpuid`, sempre com os XMM zerados. A arquitetura permite: XINUSE = 1 não garante que o estado mudou. A troca continua certa, só deixa de ser barata até o próximo `simd_reset` daquela thread. Por isso o teste mede o bit muitas vezes e recusa só quando ele fica ligado em mais de 1/4 delas; o conteúdo dos XMM tem de estar certo em todas. Um cabeçalho errado na troca (`XSTATE_BV` com o SSE e os XMM zerados) só aparece no Intel: no AMD, carregar XMM zerados já zera o bit.

   Uma `#XM` não ocorre com instruções inteiras. Se ocorrer, é tratada como as outras faltas de usuário.

8. **AES-256-GCM na imagem (T-734).** `lib/optcrypt/src/arch/x86_64.rs` troca as intrinsics por blocos `asm!`: um código só, para o host e para a imagem, sem o `cfg(target_feature = "sse2")`. Ficam os vetores da RFC e do NIST e o `dudect` no host, e os vetores no `utest`. `otls::Suite::available` passa a dar AES-256-GCM quando a CPU tem as extensões; a ordem de preferência das suítes segue a ADR 0070. O `keyd` cria volumes novos com AES-256-GCM quando a CPU tem AES-NI e PCLMULQDQ, como manda a ADR 0053; os volumes que já existem mantêm o algoritmo gravado no cabeçalho.

9. **Quando o `build-std` estabilizar**, uma ADR nova troca para os alvos próprios do SDD (ADR 0025). Só então se decide se os blocos `asm!` voltam a ser intrinsics e se o compilador pode usar SSE nos processos que pedirem no manifesto.

## Alternativas consideradas

- **Segundo alvo de usuário, `x86_64-unknown-linux-gnu` sem `std`, para os processos com SIMD.** Funciona no estável (testado acima) e daria intrinsics e ponto flutuante de hardware. Foi rejeitada por quatro motivos:
  - o compilador usaria XMM em qualquer cópia de memória, então o XINUSE desses processos nunca voltaria a zero, e o `tlsd` e o `displayd` pagariam a troca cheia (145 a 370 ciclos) em todo IPC;
  - cada biblioteca compartilhada seria compilada duas vezes, uma para cada alvo;
  - o nome do alvo diz Linux e coincide com o alvo dos testes no host, o que pediria um `cfg` próprio em todo lugar que distingue host de imagem;
  - exigiria o `rust_eh_personality` de mentira.

  Volta à pauta para o `owr` e o `oie`, que precisam de ponto flutuante de hardware no código Rust, com ADR própria, se o `build-std` não estabilizar antes.
- **Todos os processos em alvo hard-float.** Seria a mesma coisa para o sistema inteiro: a otimização da ADR 0058 deixa de valer em todo processo, e a meta de IPC de 1 µs cai no AMD. Rejeitada.
- **`target-feature=+sse2` no alvo soft-float.** O LLVM aborta com AES e escalariza o SSE2. Desligar `soft-float` é recurso a caminho de virar erro. Rejeitada.
- **Nightly ou `RUSTC_BOOTSTRAP` para o alvo próprio.** Contraria as ADRs 0002 e 0025. Rejeitada.
- **Ficar só com ChaCha20-Poly1305 e `forge` escalar.** Deixa o AES-NI sem uso, contra o SDD 9.3 e a ADR 0053, e o `forge` sem o backend SIMD que o SDD pede. Rejeitada.

## Consequências

- O AES-256-GCM e o SIMD do `forge` rodam na imagem sem mudar o alvo, o kernel, a ABI nem o custo do IPC de quem não usa SIMD.
- Há mais assembly para revisar, e em lugares novos. Cada bloco é pequeno, tem `// SAFETY:` e entra no teto da `unsafe-allowlist.toml`, e a revisão por duas pessoas da seção 17.1 vale para ele.
- Os blocos em assembly garantem tempo constante melhor que as intrinsics, porque o compilador não pode reordenar nem criar desvios dentro deles.
- Código Rust comum continua sem ponto flutuante de hardware. `owr` e `oie` continuam dependendo de outra decisão (item 9 e a primeira alternativa).
- A divisão da T-734 muda: não há trabalho no kernel. O assembly do AES-GCM, o `simd_reset` e o teste de isolamento ficam em Opus/high. O resto (`otls`, `keyd`, `tlsd`) fica em Sonnet/high.
