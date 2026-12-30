# ADR 0107: o `logd` grava o log em `/data/log`

- Status: proposta
- Data: 2026-12-30
- Origem: T-922; backlog do M3, lacuna 17
- Relaciona-se com: ADR 0036 (`logd`, itens 4 e 6), 0083 (pastas por capability), 0093 (épocas do volume)

## Contexto

O `logd` guarda as linhas só em memória. A ADR 0036 deixou a persistência
para quando houvesse o OptFS, sem mudar o protocolo.

## Decisão

1. O manifesto do `logd` pede `fs:dir:/data/log:rw`. A necessidade é
   obrigatória, então o `svcmgr` parte o `logd` depois do `optfs`. Até lá as
   linhas esperam no anel do kernel (64 KiB), e o que o anel sobrescrever é
   contado como perdido. Imagem de teste sem `optfs` usa um `sem-volume.toml`.
2. Com o volume trancado o `logd` guarda em memória (1024 linhas) e tenta de
   novo. Depois do desbloqueio grava o que tem.
3. Os arquivos são segmentos `lNNNNNNNNNNNN` de texto, uma linha por registro:
   `ts_ns nível mensagem`. Cada partida abre um segmento novo, e um segmento
   fecha em 64 KiB. Ficam os 8 mais novos (até 512 KiB); o mais velho é apagado.
4. O `logd` grava no máximo uma vez por segundo, e mais uma vez ao encerrar.
   Falha de disco não derruba o serviço nem trava o anel.
5. Ninguém ganha acesso novo ao log: não há `query` nem leitor nesta ADR. Na
   partida o `logd` só conta as linhas das partidas anteriores e diz o total.

## Consequências

- Uma queda de energia perde no máximo o último segundo.
- O log fica cifrado no volume, como o resto de `/data`.
- Toda partida com o volume desbloqueado passa a gravar, e gasta uma das 756
  montagens com escrita da ADR 0093. A T-924 tira esse limite.
- Sem volume ou sem disco nada muda: o log fica em memória.

## Alternativas

- **`logd` partir cedo e pedir a pasta depois:** exige método novo no
  `svcmgr`, um contrato a mais para o mesmo resultado.
- **Gravar só erros e avisos:** gasta a época do mesmo jeito e perde o contexto.
- **Serviço separado só para gravar:** a imagem está no limite de cota.
