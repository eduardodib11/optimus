# ADR 0097: Páginas grandes por perfil da máquina

- Status: aceita (aprovada pelo Eduardo em 2026-12-27)
- Data: 2026-12-26
- Origem: T-890 (SDD v1.0, seções 12.12 e 15.2)
- Relaciona-se com: ADR 0034 (manifesto), 0082 (altera o item 6 da decisão), 0084, 0087, 0088

## Contexto

O manifesto pede páginas grandes com um número fixo: 228 MiB para o `modeld` e 62 MiB para o `oie`. São os valores do Lite, e valem em qualquer máquina. Com 8 GiB de RAM o `modeld` continua com 228 MiB, então:

- o Granite 4.2 3B do Básico (2.142 MiB) não carrega, e o sistema fica com o modelo de 350M;
- o codificador de embeddings (114 MiB) não cabe junto do 350M, e o `Embed@1` responde `Unavailable`.

No Lite a segunda parte já era esperada: a ADR 0087, item 8, deixa só a busca por palavras lá. Os dois modelos e o cache do `oie` pediriam 404 MiB de páginas grandes, e a reserva da máquina de 512 MiB tem 296. Os 12 MiB da ADR 0096 não mudam isso, porque são de fora da reserva.

## Decisão

1. **Até três valores por serviço.** `mem:pages:` ganha o perfil: `mem:pages:lite:228MiB?`, `mem:pages:medio:1092MiB?`, `mem:pages:basico:2256MiB?`. A forma sem perfil continua valendo e é a do Lite em todos. Perfil que falta num serviço usa o valor do perfil abaixo.
2. **Um perfil só para a máquina toda.** Ao partir, o `svcmgr` soma o que os manifestos pedem em cada perfil e fica com o mais alto cuja soma cabe na reserva. A escolha vale até o próximo boot e vai para o log. Se nem o Lite couber, vale a regra de hoje: quem não recebe parte sem páginas grandes.
3. **Valores iniciais**, a conferir na implementação:

   | Perfil | `modeld` | `oie` | Soma | O que cabe |
   |---|---:|---:|---:|---|
   | Lite (512 MiB) | 228 | 62 | 290 | 350M, uma sessão de 4.096 tokens |
   | Médio (4 GiB, testes noturnos) | 1.092 | 680 | 1.772 | 1B e embeddings, quatro sessões de 4.096 |
   | Básico (8 GiB) | 2.256 | 1.360 | 3.616 | 3B e embeddings, quatro sessões de 8.192 |

4. **O kernel não muda.** A reserva, a classe de cota e o `SPLIT` da ADR 0082 já servem. Mudam o `mkmanifest`, o `oman` e o `svcmgr`.
5. **Conferência no build.** Valor de um perfil menor que o do perfil abaixo, perfil repetido ou nome desconhecido param o build.

## Alternativas consideradas

- **Dar ao `modeld` tudo o que sobrar da reserva:** uma linha no manifesto, mas o cache do `oie` cresce junto com o modelo e ficaria sem nada, ou com um número fixo de novo. Rejeitada.
- **Porcentagem da reserva:** no Lite a folga é de 6 MiB, e qualquer mudança no tamanho da reserva tiraria o modelo ou o cache. Rejeitada.
- **Uma imagem por perfil:** o SDD pede o mesmo código em todos os perfis. Rejeitada.
- **Trocar os dois modelos na memória do Lite, um de cada vez:** cada troca leria mais de 100 MiB do disco, no meio de uma conversa. Rejeitada.
- **Codificador menor ou em 4 bits no Lite:** teria de caber em 6 MiB. Rejeitada.

## Consequências

- O Básico passa a usar o modelo de 3B e a busca por significado. A T-866 só consegue medi-lo depois disto.
- No Lite nada muda: `Embed@1` responde `Unavailable` e a memória da IA busca por palavras.
- Uma máquina entre dois perfis fica com o de baixo, e parte da RAM sobra. A de 1 GiB fica com o do Lite.
- `mem:quota` continua com um valor só. Se o modelo de 3B pedir mais memória comum ao `oie`, isso aparece na medida da implementação.
- A frase "no máximo um por serviço" das notas da ADR 0082 deixa de valer.

## Notas da implementação (T-890, 2026-12-27)

- **O `oie` no Básico pede 1.792 MiB, não 1.360.** A reserva de uma máquina de
  4 GiB mede 3.862 MiB no QEMU q35, e a soma de 3.616 cabia nela: o Médio
  nunca era escolhido e o 3B ia para 4 GiB. Com 4.048 MiB de soma o Básico
  não cabe em 4 GiB, porque a reserva ali não passa de 4.096 menos os 192 que
  ficam de fora. A sobra fica parada na reserva, que não serve a mais nada.
- **Reserva medida:** 8 GiB dão 7.946 MiB. O `cargo xtask test pressure` parte
  a imagem de sempre com 512 MiB, 4 GiB e 8 GiB e confere o perfil de cada uma.
- **Como o `svcmgr` sabe se cabe.** Faz o `SPLIT` de uma cota do tamanho da
  soma e a apaga em seguida: nenhuma syscall nova.
- **Uma máquina de 2 GiB fica com o Médio**, porque a soma dele (1.772 MiB)
  cabe na reserva. A regra do item 2 vale sobre o "fica com o de baixo" das
  consequências, que se aplica a quem não cobre a soma do perfil de cima.
- **`mem:quota` do `modeld`:** de 4 para 6 MiB. Com 4 o serviço caía por falta
  de memória no meio da carga do 3B; a T-866 mediu no host dois segmentos de
  heap, além do binário, da pilha e do anel. A carga inteira do 3B com este
  valor ainda não foi vista no QEMU: é o `bench-ai` do Básico que a mostra.
