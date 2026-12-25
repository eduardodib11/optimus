# ADR 0084: `oie`: ponto flutuante por `asm!`, pacote de modelo, sessões e gramática

- Status: aceita (aprovada pelo Eduardo em 2026-12-24); o item 4 foi ajustado pela ADR 0092
- Data: 2026-12-24
- Origem: backlog do M8, T-804 (SDD v1.0, seções 12.12, 12.13, 14.5 e 15.2); pendência da ADR 0025 e do item 9 da ADR 0078
- Relaciona-se com: ADR 0002, 0021 (motor próprio), 0025 (alvo soft-float), 0078 (SSE por `asm!`), 0018 (assinaturas), 0082 (páginas grandes), 0088 (modelos)

## Contexto

O `oie` precisa de ponto flutuante de hardware, e os processos de usuário compilam para um alvo sem ele (ADR 0025). A ADR 0078 liberou `asm!` com SSE inteiro e deixou de fora AVX e SIMD de ponto flutuante "para a ADR dos kernels do `oie`". O `build-std`, que resolveria de outro jeito, segue instável: em março de 2026 as RFCs 3874 e 3875 ainda estavam em revisão, sem data.

Teste feito para esta ADR, com o rustc 1.97.0 do `rust-toolchain.toml` e o alvo `x86_64-unknown-none`: um produto escalar de `f32` com AVX2 e FMA e outro com `vpdpbusd` em ZMM, ambos em `asm!` com os registradores declarados como saída descartada, compilam e geram as instruções esperadas. O mesmo cálculo em Rust comum vira chamadas a rotinas de software.

O kernel já salva o estado de AVX e AVX-512 (`XCR0_USER`, `arch/x86_64/fpu.rs`), mas não o de AMX.

## Decisão

1. **O alvo não muda; o cálculo pesado vai em `asm!`.** `ai/oie/src/arch/` entra na lista de caminhos com assembly da ADR 0078, item 2, e `ai/oie` na `unsafe-allowlist.toml`. Valem as regras do item 3 dela, com estas mudanças, só nesse caminho:
   - registradores YMM e ZMM e instruções de ponto flutuante SSE, AVX2, FMA e F16C são permitidos; `ldmxcsr`, `fxrstor` e `xsetbv` continuam proibidos, e o MXCSR fica no padrão;
   - todo bloco com YMM ou ZMM termina com `vzeroupper`;
   - cada bloco faz uma operação inteira sobre vetores (produto escalar, soma escalada, softmax, normalização) e não guarda valor em registrador entre blocos.
   O Rust em volta usa `f32` só fora dos laços quentes, por software.
2. **Níveis.** SSE2 (base, qualquer x86-64) e AVX2 com FMA são obrigatórios no M8. AVX-512 com VNNI entra só se a medição mostrar ganho. AMX fica para depois, porque pede mudança no kernel. O nível é escolhido na partida pelo CPUID. Os testes comparam cada nível com a versão escalar dentro de uma tolerância fixa; o resultado de um mesmo nível é igual bit a bit seja qual for o número de threads.
3. **Threads.** Uma por CPU, até o `max_threads` do manifesto (4 no M8), dividindo cada operação por linhas. Prioridade de IA em primeiro plano (ADR 0081, item 9). Ao fim de cada token, `simd_reset` devolve o estado inicial, com os componentes AVX incluídos.
4. **GGUF.** Leitor próprio em `lib/ogguf`, com `forbid(unsafe_code)` e alvo de fuzz: versão 3, só os tipos `Q4_K`, `Q5_K`, `Q8_0`, `F16` e `BF16`. Todo deslocamento, tamanho e contagem é conferido contra o arquivo antes do uso. Arquitetura desconhecida é recusada.
5. **Arquiteturas do M8.** Decodificador com RoPE, GQA, SwiGLU e RMSNorm, com os multiplicadores da família Granite como parâmetros; e um codificador para embeddings (ADR 0087). Modelo híbrido, com camadas de atenção linear ou de espaço de estados, fica fora: o SDD 12.12 não os lista.
6. **Pacote `.omdl`.** Cabeçalho, manifesto (arquitetura, quantização, licença, avaliações, RAM mínima), o GGUF alinhado a 2 MiB e um bloco de assinaturas. O manifesto leva o BLAKE3 do GGUF, e a assinatura cobre o manifesto. No M8 há só Ed25519, com chave de teste; o lugar da ML-DSA-65 fica reservado. **Pacote só com Ed25519 não vale para release:** a assinatura híbrida da ADR 0018 é obrigatória quando a ML-DSA-65 chegar, no M10.
7. **O `modeld` carrega, o `oie` calcula.** O `modeld` lê a partição `models`, confere assinatura e hash já na memória final (páginas que ninguém mais escreve) e entrega ao `oie` o objeto só com `READ` e `MAP`. O `oie` não vê disco, não confere assinatura de si mesmo e, se cair, volta sem recarregar os pesos. Isto fecha a lacuna 5 do modelo de ameaças para o `.omdl`.
8. **Contrato `optimus.ai.Infer@1`.** `abrir(modelo, contexto)`, `acrescentar(papel, texto)`, `gerar(gramática, limite, temperatura, semente)`, `cancelar` e `fechar`; os tokens saem por anel SPSC. O cliente escolhe o papel numa lista fechada (`sistema`, `usuario`, `assistente`, `dado`), e o `oie` monta os marcadores do modelo. **O texto nunca vira token de controle:** um `<|end_of_text|>` escrito num e-mail é tokenizado como texto comum.
9. **Sessões separadas.** Cada sessão tem o próprio cache KV, preso ao badge do cliente. O cache de prefixo só é compartilhado entre sessões do mesmo cliente, para o leitor não descobrir, pelo tempo, o que o planejador processou. O `oie` não grava texto em log.
10. **Cache KV** em blocos de 2 MiB da cota de páginas grandes, em `F16` primeiro e em 8 bits em seguida (T-825). O prefixo fixo (instruções e catálogo de ferramentas) é calculado uma vez depois da carga, em segundo plano, e o catálogo tem teto de 1.500 tokens. Sem isso, a meta de primeiro token (2 s no Básico) seria inviável em CPU, porque cada pedido reprocessaria milhares de tokens.
11. **Gramática.** Um formato interno só, com autômato de pilha sobre bytes, para OPS, JSON de esquema e texto livre com tamanho máximo. A cada token o `oie` mascara os que não continuam uma frase válida, percorrendo o vocabulário em árvore de prefixos. A gramática chega do cliente em texto, com limite de 64 KiB, e é entrada hostil (fuzz). Se o limite de tokens acaba antes de a frase fechar, o resultado é `Incompleto`, nunca um plano pela metade.

## Alternativas consideradas

- **Segundo alvo, `x86_64-unknown-linux-gnu` sem `std`, para o `oie`** (primeira alternativa da ADR 0078): permite intrinsics e `f32` nativo. O custo de troca de contexto que a derrubou lá pesaria pouco aqui, porque o `oie` quase não faz IPC. Mas compila cada biblioteca duas vezes, usa um alvo com nome de Linux e pede um `rust_eh_personality` falso, para evitar escrever uns dez blocos de assembly. Rejeitada para o `oie`; o `owr` (M11), que executa ponto flutuante arbitrário, terá de olhar de novo.
- **Nightly ou `RUSTC_BOOTSTRAP`:** contraria as ADRs 0002 e 0025. Rejeitada.
- **Só inteiros (modelo todo em Q8 com ponto fixo):** dispensaria ponto flutuante, mas softmax, normalização e RoPE em ponto fixo mudam o resultado do modelo e impedem comparar com uma referência. Rejeitada.
- **O `oie` lê o arquivo de modelo, como diz o SDD 12.1:** junta o parser hostil, a conferência de assinatura e o acesso ao disco no mesmo processo. Rejeitada.

## Consequências

- Há mais assembly para revisar, em outra crate. O teto entra na `unsafe-allowlist.toml` com a T-823.
- O `xtask check` precisa distinguir caminhos: YMM, ZMM e ponto flutuante só em `ai/oie/src/arch/`.
- O TCG do QEMU emula AVX2 devagar. A CI de PR usa um modelo sintético minúsculo, e os modelos reais rodam em KVM (ADR 0088).
- Os tokens por segundo na CPU são limitados pela banda de memória: cada token lê o modelo inteiro. Um modelo de 2,1 GiB numa máquina que lê 20 GB/s não passa de uns 9 tokens por segundo (estimativa, a medir na T-866).
- Qualquer mudança no que está acima exige ADR nova.

## Decisões aprovadas

1. Cálculo em `asm!` com AVX2 e FMA, sem mudar o alvo.
2. `modeld` separado do `oie`, que fica sem acesso a disco.
3. No M8, pacotes assinados só com Ed25519 e chave de teste; híbrida obrigatória para release.
4. Modelos híbridos (atenção linear, espaço de estados) fora do M8.
