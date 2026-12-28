# ADR 0101: O `virtio-blk` e o `modeld` esperam menos durante a leitura

- Status: aceita (aprovada pelo Eduardo em 2026-12-27)
- Data: 2026-12-27
- Origem: T-866 (SDD v1.0, seção 15.2)
- Relaciona-se com: ADR 0060 (laço de eventos), 0063 (altera o item 6 da decisão), 0084 (item 7)

## Contexto

O `virtio-blk` só olha o anel de submissões e o `used ring` quando vence um `recv` de 5 ms (ADR 0063, item 6), e o `modeld` dormia 1 ms entre as olhadas no anel de conclusões. Cada ida ao disco paga essa espera. A carga dos pesos do Granite 350M (226 MiB) pede cerca de 27 mil pedidos do `modeld` e não terminou em 19 minutos em KVM (PR #403, job `bench`).

Medido em QEMU sem KVM, no mesmo disco, em cerca de 100 s: 1.800 pedidos do `modeld` como estava e 10.400 com os dois prazos em 50 µs.

## Decisão

1. O `virtio-blk` usa prazo de 50 µs no `recv` enquanto há leitura em voo ou houve uma há menos de 20 ms. No resto do tempo o prazo continua em 5 ms.
2. O `modeld` espera a conclusão dormindo 50 µs. Ele só lê o disco na carga.
3. Sem mudança no kernel nem nos contratos. `virtio-net`, `virtio-input` e `virtio-gpu` não mudam.

## Alternativas consideradas

- **Esperar a IRQ e o `recv` juntos:** pede syscall nova (ADR 0060, item 4).
- **50 µs o tempo todo:** 20 mil acordadas por segundo com o disco parado.
- **Só aumentar os prazos dos testes:** não muda o tempo de carga do modelo na máquina do usuário.

## Consequências

- Mais acordadas de CPU enquanto há leitura. Parado, nada muda.
- Escrita não encurta o prazo; se o custo dela pesar, a mudança pede outra ADR.
- Qualquer mudança no que está acima exige ADR nova.
