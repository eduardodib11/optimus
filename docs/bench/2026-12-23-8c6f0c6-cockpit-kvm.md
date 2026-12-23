# Quadros do Cockpit em KVM (2026-12-23, T-743)

- Commit: `8c6f0c6` (PR #305; o runner mede o merge `c71e026`)
- Workflow "Bench em KVM": `cargo xtask bench-cockpit --release`
- CPU do host: AMD EPYC 7763 (KVM aninhado do runner do GitHub), QEMU 8.2.2, tela 640x480

| Modo | Desenho | Entrega |
|---|---:|---:|
| repouso | 4366 µs | 32704 µs |
| repouso | 3965 µs | 10165 µs |
| tarefa | 2582 µs | 10205 µs |
| repouso | 4075 µs | 10257 µs |
| conversa | 571 µs | 10199 µs |
| conversa | 450 µs | 10184 µs |
| conversa | 595 µs | 10219 µs |
| tarefa | 2144 µs | 10190 µs |
| foco | 325 µs | 10164 µs |
| foco | 208 µs | 10188 µs |
| alerta | 718 µs | 10171 µs |
| resgate | 840 µs | 10182 µs |
| repouso | 4082 µs | 10188 µs |
| repouso | 4227 µs | 10173 µs |

Na meta de 30 quadros por segundo (33,3 ms por quadro), desenho mais entrega
ficou em até 14,7 ms em 13 dos 14 quadros. O primeiro Repouso passou: 37,1 ms
(4,4 ms de desenho e 32,7 ms de entrega); a causa não foi investigada.

Limites: são redesenhos pontuais, por troca de modo ou de estado, e não uma
animação contínua; o build é o de teste; o desenho é de um `virtio-gpu` em
640x480, não de hardware real.
