# ADR 0104: ASLR dos processos de usuário

- Status: aceita (aprovada pelo Eduardo em 2026-12-30)
- Data: 2026-12-30
- Origem: T-907 (SDD v1.0, seção 6.5; ADR 0039, item 8)
- Relaciona-se com: ADR 0025 (alvos de compilação), 0029 (altera o carregador e o `root`), 0039 (altera o item 2, fecha o item 8), 0082 (páginas grandes)

## Contexto

O SDD 6.5 pede ASLR com 30 bits ou mais em usuário. Hoje só o heap é sorteado (23 bits, ADR 0039). O resto fica no mesmo lugar em todo processo e em todo boot:

| Região | Hoje |
|---|---|
| Código e dados | `0x20_0000`, `ET_EXEC` |
| Pilha inicial | topo em `0x7fff_ffff_0000` |
| Pilhas das outras threads | a partir de 32 TiB |
| Buffer de IPC, anéis, MMIO, memória compartilhada | cerca de 170 constantes `*_VA` em 70 arquivos |

Quem corrompe a memória de um serviço já sabe onde estão o código e a pilha. O `oelf` já valida PIE, e o kernel já entrega entropia por `sys_info(5)`.

Um protótipo descartável, só com código e pilha sorteados, passou em `test boot` e `test pressure`, em QEMU sem KVM e sem mexer em nenhuma cota:

| Medida (perfil de desenvolvimento) | Hoje | PIE com `RELA` | PIE com `RELR` |
|---|---|---|---|
| Bootfs (teto de 16 MiB) | 13,34 MiB | 15,05 MiB | 13,81 MiB |
| Boot normal | passa | falha: `pcid` não parte, `statd` cai em laço | passa |
| Partida dos serviços, 3 boots | 2,60 a 2,63 s | não medida | 2,50 a 3,01 s |

A falha com `RELA` não foi investigada; a suspeita é a cota desses serviços, que são pequenas.

## Decisão

1. **Cada processo é sorteado ao nascer**, também quando reinicia. Dentro da metade baixa, cada tipo de região tem uma janela só sua, então duas regiões nunca disputam endereço:

   | Janela (TiB) | Região | Passo | Entropia |
   |---|---|---|---|
   | 0 a 1 | nada do `ostd`; só testes de `vm_map` | | |
   | 1 a 9 | código e dados | 4 KiB | 31 bits |
   | 9 a 17 | mapeamentos (`mmap`) e buffer de IPC | 4 KiB | 30,9 bits |
   | 17 a 25 | pilhas das outras threads | 4 KiB | 31 bits |
   | 25 a 105 | heap | 64 KiB | 30,3 bits |
   | 105 a 120 | páginas de 2 MiB | 2 MiB | 22,9 bits |
   | 120 a 128 | pilha inicial | 4 KiB | 31 bits |

2. **Exceção ao SDD: páginas de 2 MiB ficam com 22,9 bits.** Com esse alinhamento, nem o espaço inteiro daria mais de 26. Só os pesos dos modelos e o cache do `oie` as usam, sem ponteiros nem código.
3. **Quem carrega sorteia código e pilha; o próprio processo sorteia o resto.** O kernel sorteia só para o `root`; o `root`, para o `svcmgr`; o `svcmgr`, para os serviços. Não há syscall nova nem mudança na ABI. O carregador não ganha poder: já tem a capability do espaço do filho.
4. **Todo binário de usuário vira PIE estático, com relocações `RELR`.** O `oelf` passa a validar e aplicar `RELR`. O carregador reloca a cópia antes de mapeá-la no filho, numa passada só (no protótipo, procurar o segmento a cada relocação levou a partida a 4,3 a 5,1 s): W^X continua valendo e o processo nunca se reloca sozinho. Depois da migração, `ET_EXEC` é recusado.
5. **As constantes `*_VA` viram deslocamentos** a partir da base sorteada da janela, com um tipo próprio no `ostd::vm`. Um endereço fixo esquecido não compila. A distância entre os mapeamentos de um processo continua fixa.
6. **O heap ganha uma fase sorteada.** Os segmentos deixam de começar em múltiplo de 2 MiB e passam a começar em múltiplo de 2 MiB mais a fase, em passos de 64 KiB (o maior alinhamento que o `oalloc` promete). Achar o segmento de um ponteiro custa uma leitura e duas somas a mais. Se alocar e liberar em sequência, medido no host, perder mais de 5%, esta parte volta ao Eduardo antes do merge.
7. **Sem entropia, o sistema sobe assim mesmo**, com a mistura de reserva e o aviso da ADR 0039. O `root`, que nasce antes, fica no endereço de ligação, também com aviso.
8. **Não há opção para desligar.** Para ler um `rip` de falha, o `svcmgr` registra a base do processo só depois que ele morre.

## Alternativas consideradas

- **O kernel escolhe o endereço no `vm_map`:** protege também quem não usa o `ostd`, mas põe política no kernel, muda a ABI e obriga o kernel a procurar faixa livre. Rejeitada.
- **O processo se reloca ao partir:** o carregador fica mais simples, mas a tabela de ponteiros precisa nascer gravável e o código de partida roda antes de estar relocado, com mais `unsafe`. Rejeitada.
- **`RELA`:** o `oelf` já lê, mas gasta 1,2 MiB a mais e deixa menos de 1 MiB até o teto do bootfs. Rejeitada.
- **Um sorteio por mapeamento:** esconde também a distância entre eles, mas cada um pode custar 8 KiB a mais de tabelas de página, e os drivers têm até dez, com cotas de 512 a 768 KiB. Rejeitada.
- **Deixar o heap com 23 bits:** não toca no `oalloc`, mas fica abaixo do SDD. É a saída se a medida do item 6 for ruim.

## Consequências

- Bootfs 0,47 MiB maior e cada serviço até 44 KiB maior na RAM (medido).
- Mais tabelas de página: estimativa de até 24 KiB por processo. As cotas pequenas podem subir; os manifestos somam 158,9 dos 164 MiB do `svcmgr`, que gasta uns 3 MiB.
- Um ponteiro vazado ainda revela a região dele inteira. ASLR não impede o ataque, só o encarece: cada reinício sorteia de novo, e o `svcmgr` desiste do serviço na sexta falha em 60 s.
- Falhas que dependem de endereço deixam de se repetir igual a cada boot.
- Fica de fora: sorteio dentro da página da pilha, distância entre mapeamentos, canais laterais (T-906) e o deslocamento de KASLR que o kernel escreve no log.

## Implementação e aceite

Cerca de cinco PRs: carregador e PIE; janelas do `ostd` com o buffer de IPC e as pilhas; drivers; demais serviços e IA; heap.

- `cargo xtask test boot` compara três boots: código, pilha inicial, pilha de thread, `mmap` e heap mudam em todos. Os endereços vêm de um programa de teste, nunca de um serviço.
- `oelf` recusa `RELR` malformado, com testes no host e fuzzing. O `oalloc` com fase passa no Miri.
- O IPC e o `bench-ai` não pioram além do ruído, em KVM. `cargo xtask test all` verde.
