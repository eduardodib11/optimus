# ADR 0075: `gpu-hal` e `forge`: contrato do renderizador, formato de superfície e fontes OFL

- Status: proposta (T-702; espera a aprovação do Eduardo antes de T-710, T-711 e T-712)
- Data: 2026-12-22
- Origem: backlog do M7, T-702 (SDD v1.0, seção 11.1)
- Relaciona-se com: ADR 0003 (sem crates externas), 0021 (SIMD do `oie`), 0025 (alvos soft-float), 0041 (Cockpit, itens 1, 6, 7 e 10), 0047 (`DisplayDevice`), 0074 (`displayd`)

## Contexto

O SDD descreve o `gpu-hal` como uma "API explícita estilo Vulkan: buffers, filas, fences, shaders SPIR-V" e o `forge` como renderizador de "vetores, texto e efeitos; backends GPU e software (SIMD)". No M7 só existe o `virtio-gpu` 2D (ADR 0047), sem 3D; GPU de verdade chega com o Intel Xe no M12.

Há uma restrição que o SDD não previa: os processos de usuário compilam para `x86_64-unknown-none`, que é soft-float (ADR 0025). Ponto flutuante vira chamada de biblioteca, lenta, e SSE não está ligado em usuário. É o mesmo motivo pelo qual o AES-GCM ainda não roda no `tlsd` (pendência T-734).

Falta fixar o contrato do `gpu-hal` sem desenhar a GPU antes da hora, o formato de pixel das superfícies, o modelo numérico do `forge` e as fontes.

## Decisão

1. **`gpu-hal` é biblioteca, não processo.** `lib/gpu-hal`, ligada só ao `displayd` (o único com o `DisplayDevice`, ADR 0047). A forma é a do SDD, reduzida ao que o M7 usa: `Device` (modos, perda de dispositivo), `Buffer` (memória de quadro e de superfície), `Queue::submit(&[Command])` e `Fence`. Na v1 os comandos são `Fill`, `Copy`, `Blend` e `Present`, executados na CPU; `Present` vira o `present` do `DisplayDevice`. Shaders SPIR-V e filas de GPU entram com o backend do Intel Xe (M12), por ADR própria, sem mudar quem chama.
2. **O `DisplayDevice` completa a parte que falta.** `create_buffer` (o `MemoryObject` do quadro, criado pelo driver e mapeado pelo `displayd`) e `events` (troca de modo, perda de dispositivo) entram no `display.oidl` na T-710, como a ADR 0047, item 1, já previa.
3. **Formato de superfície.** Quadro de vídeo: `XRGB8888` (ADR 0047). Superfície de cliente: `ARGB8888` com alfa pré-multiplicado, valores em sRGB, linha alinhada a 16 bytes, com o `stride` declarado em `create_surface`. A mistura é feita em sRGB, como na maioria dos compositores; mistura em luz linear fica para o perfil Premium com GPU. Um só formato na v1: menos código no `displayd`, que é TCB.
4. **`forge` em ponto fixo.** `lib/forge`, `no_std` com `alloc`, `#![forbid(unsafe_code)]`. Coordenadas em ponto fixo 24.8, cobertura do antialiasing por área acumulada por linha de varredura, cores em inteiros de 8 bits. Nada de `f32` ou `f64` no caminho de desenho. Primitivas da v1: retângulo (com canto arredondado), caminho de linhas e curvas quadráticas e cúbicas, traço, preenchimento par-ímpar e não nulo, recorte retangular e gradiente linear e radial. Sem desfoque e sem partículas no Lite (ADR 0041, item 7).
5. **SIMD depois.** O backend de software da v1 é escalar. A versão SIMD que o SDD pede depende da ADR de SSE em usuário, a mesma da T-734; quando ela sair, o `forge` ganha o backend SIMD atrás do mesmo contrato, conferido pelas mesmas imagens de referência.
6. **Contrato do renderizador.** O `forge` desenha numa `Target` (um retângulo de pixels `ARGB8888` com `stride`) a partir de uma lista de comandos; não sabe de superfícies, IPC nem `gpu-hal`. O `holo` e o `cockpit` usam o `forge` para pintar a própria superfície; o `displayd` usa só a parte de texto e retângulos, para a faixa. A saída é determinística: os testes de aceite comparam somas de verificação de imagens de referência, no host e na imagem.
7. **Texto.** Parser OpenType próprio, só leitura, que aceita contornos TrueType (`glyf`, curvas quadráticas) e recusa CFF, CFF2 e fontes variáveis na v1. As tabelas lidas são `head`, `hhea`, `hmtx`, `maxp`, `cmap` (formatos 4 e 12), `loca`, `glyf`, `kern` e o subconjunto de `GPOS` e `GSUB` que o latim, o grego e o cirílico usam (kerning, ligaduras simples, marcas combinantes). O bytecode de hinting TrueType não é executado: o hinting leve é nosso, alinhando alturas e hastes horizontais à grade de pixels. Cache de glifos por tamanho, com teto de memória. O parser é entrada não confiável para fins de teste e tem alvo de fuzz (T-712, T-742), mesmo que as fontes da imagem sejam assinadas.
8. **Fontes.** Duas famílias com licença OFL 1.1, em arquivos TTF estáticos e sem modificação: **Inter** (interface) e **JetBrains Mono** (Resgate, terminal e números tabulares). As duas cobrem latim, grego e cirílico. Os arquivos ficam em `data/fonts/` com o `OFL.txt` de cada uma; o `cargo xtask check` confere o SHA-256 de cada arquivo, como faz com `data/trust/roots.der`. Não fazemos subconjunto: o Inter tem nome reservado (RFN) e a OFL proíbe usar o nome numa versão modificada. Quatro pesos na v1: Inter Regular, Medium e Semibold, JetBrains Mono Regular.
9. **Sem crates externas.** Raster, texto, parser e cache são próprios (ADR 0003). Ferramentas de host que geram imagens de referência podem usar crates (ADR 0003, exceção de ferramentas).

## Alternativas consideradas

- **`gpu-hal` como processo próprio entre o `displayd` e o driver:** um salto de IPC a mais por quadro sem ganho de isolamento, já que só o `displayd` o usaria. Rejeitada.
- **Ponto flutuante no `forge`:** código mais simples, mas soft-float derruba o orçamento de 30 fps no Lite. Rejeitada até existir SSE em usuário.
- **Executar o bytecode TrueType:** hinting mais fiel, mas é uma máquina virtual inteira dentro de quem desenha a faixa. Rejeitada na v1.
- **Noto Sans e Noto Sans Mono:** cobertura maior, mas arquivos maiores e sem ganho para os três alfabetos da v1. Ficam como alternativa se o Eduardo preferir.
- **Fonte bitmap embutida (como a da ADR 0040):** rejeitada pela ADR 0041, item 6.

## Consequências

- Novas crates `lib/gpu-hal` e `lib/forge`, ambas com `#![forbid(unsafe_code)]`. O mapeamento de `MemoryObject` já é do `ostd`; se o acesso ao quadro pedir `unsafe` novo, ele entra no orçamento de `lib/ostd/src/arch`, com `// SAFETY:` (ADR 0041, item 10).
- A imagem cresce com as fontes (da ordem de 1 a 1,5 MiB nos quatro arquivos); o número exato entra no relatório da T-743.
- O backend SIMD e a mistura em luz linear ficam registrados como pendências, presas à ADR de SSE em usuário.
- Qualquer mudança no que está acima exige ADR nova.

## Decisões para aprovação

1. `gpu-hal` como biblioteca do `displayd`, com comandos de CPU na v1 e a forma estilo Vulkan preservada para o M12.
2. Superfície `ARGB8888` pré-multiplicada em sRGB, um formato só.
3. `forge` em ponto fixo, escalar na v1; SIMD depois da ADR de SSE em usuário.
4. Fontes Inter e JetBrains Mono (OFL), sem subconjunto, conferidas por SHA-256.
