# FAH

> **O FAH mudou de casa.** Agora fica tudo em [finjackin1/FAH](https://github.com/finjackin1/FAH): código, versões novas e avisos de problema. A 2.0.0 é a última versão publicada aqui, e a partir dela o FAH procura as atualizações lá sozinho.

Equalizador, Som 3D para fone e microfone limpo para todo o som do Windows. Um programa só, feito em Rust: abriu, usou, sem precisar de cabo virtual.

O FAH funciona de dois jeitos e escolhe sozinho:

- **Sem cabo:** é só abrir. O FAH baixa o som original de cada programa a quase nada, trata uma cópia e toca a cópia no mesmo aparelho. O volume que você vê no Windows não muda, e tudo volta ao normal quando o FAH fecha.
- **7.1 sem cabo:** quando um jogo abre, o FAH manda o som dele para outra saída do PC que ninguém está usando, muda e com o Windows Sonic ligado, e toca o resultado na sua saída com o equalizador. Serve monitor, saída óptica, outra caixa ou fone e até uma que esteja desativada no Windows: o FAH testa sem fazer barulho, liga se precisar e passa para a próxima se uma sumir. Quando o jogo fecha, ela volta a ser como era. Um jogo que só manda estéreo fica no modo sem cabo comum.
- **Com cabo virtual:** o FAH usa tudo o que o cabo permite, inclusive o 7.1 dos jogos e o microfone limpo.

| | Sem cabo | Com o Virtual Audio Cable pago |
|---|---|---|
| Equalizador e Som 3D | Sim | Sim |
| 7.1 dos jogos | Em jogos que aceitam, se o PC tiver outra saída de som sem uso. O 3D é o do Windows Sonic | Sim, com o Som 3D do FAH |
| Microfone limpo | Sim, se a placa de som tiver Mixagem estéreo e nada plugado nela | Sim |
| Gravar ou transmitir só o som de um programa (OBS, tela do Discord) | Sim, se o PC tiver outra saída de som sem uso. Sai o som original, sem efeitos | Sim |
| Sons protegidos | Tocam sem efeitos | Sim |

Nos dois jeitos, as chamadas (Discord, Teams e outros) tocam direto na sua saída, sem efeitos.

## O que funciona no seu PC

Tudo abaixo é sem cabo. Com o Virtual Audio Cable pago, essas limitações não valem.

| Seu PC tem | Equalizador e Som 3D | 7.1 dos jogos | Microfone limpo |
|---|---|---|---|
| Só um aparelho USB, Bluetooth ou HDMI | Sim | Não: o jogo toca em estéreo, com o Som 3D do FAH | Só se a placa de som interna tiver Mixagem estéreo e nada plugado nela |
| Só a placa de som interna (alto-falante do notebook, fone no P2) | Sim | Não: igual acima | Não |
| Dois ou mais aparelhos (um monitor com som já conta) | Sim | Sim, em jogos que aceitam | Igual à primeira linha |

Quando o microfone limpo não dá, o seu microfone continua funcionando normal, só que sem a limpeza do FAH.

### Testado

Num PC só, com Windows 11 (versão 24H2), sem cabo:

- Caixa Bluetooth, caixa USB, DAC USB (CX31993) e monitores com som por HDMI / DisplayPort.
- Música e vídeo no navegador, com o volume do Windows de 2% a 100%.
- Trocar de aparelho com o som tocando, e um aparelho sumir no meio.
- Microfone USB saindo limpo pela Mixagem estéreo de uma placa Realtek.
- 7.1 com um programa de teste que imita um jogo, abrindo, fechando e sem outra saída livre.
- O FAH ser fechado à força: os volumes e a saída padrão voltaram ao normal.

### Ainda não testado

- Jogos de verdade em 7.1, com ou sem anticheat.
- Chamada de verdade no Discord ou no Teams.
- OBS, Discord, Medal, Game Bar, NVIDIA e AMD gravando de verdade. O jeito de gravar um programa só foi testado com um gravador de teste.
- DAC ou amplificador USB em 384 kHz / 32 bits.
- Virtual Audio Cable pago com esta versão.
- Windows 10, placas de som que não sejam Realtek e dias seguidos aberto.

### Onde pode dar problema

- **Gravar só o som de um programa** (OBS, Discord, Medal, Game Bar): com um gravador desses aberto, o FAH toca os programas mudos em outra saída sem uso, e o gravador pega o som original deles, sem os efeitos. Se o PC só tiver uma saída, esse som sai quase mudo: grave o PC inteiro ou, no OBS, escolha o FAH na captura de áudio.
- **Gravar o PC inteiro durante um jogo em 7.1 sem cabo:** a gravação pode sair baixa, porque segue o volume do Windows.
- **Sons protegidos:** o Windows não deixa o FAH tratar alguns programas. Eles tocam direto, sem efeitos, e o FAH avisa.
- **Jogo aberto antes do FAH:** fica em estéreo até você fechar e abrir o jogo.
- **7.1 sem cabo:** o 3D é o do Windows Sonic, que soa diferente do 3D do FAH.
- **Algo plugado na placa de som interna:** o microfone limpo sem cabo para, e o microfone volta a passar direto.
- **Atraso:** o som tratado chega um pouco depois do original. Em jogo de ritmo pode dar para notar.

Achou outro problema? Abra uma [issue](https://github.com/finjackin1/FAH/issues) contando o aparelho, o programa e o que aconteceu.

## O que ele faz

- **Equalizador** gráfico e paramétrico, com graves, agudos e limitador. Todo o som sai 6 dB mais baixo, para o equalizador ter espaço sem distorcer; dá para mudar ou tirar em Ajustes (Folga do som). O microfone não muda.
- **AutoEQ:** correções medidas para milhares de fones, a partir do projeto [AutoEq](https://github.com/jaakkopasanen/AutoEq).
- **Som 3D para fone:** coloca os canais que os jogos mandam (até 7.1) em volta de você, com medições de cabeça do SADIE II. Música e vídeo tocam inteiros em cada caixa virtual.
- **Microfone:** cancelamento de ruído com IA (DPDFNet), detecção de voz (Silero VAD), corte de tosse e espirro (rede própria, treinada para o FAH) e volume da voz acertado sozinho (AGC2 do WebRTC). O cancelamento descansa quando nenhum programa usa o microfone.
- **Mixer:** volume por programa e por aparelho, programa preso a um aparelho, cópia do som para outra saída e envio do som de um programa para o microfone. Clique no nome de um aparelho para mudar o nome dele, no FAH e no Windows. Um site aberto como aplicativo, com perfil de navegador próprio, aparece separado do navegador, com nome e volume dele; fixar em um aparelho vale para os dois, porque o Windows fixa por programa.
- **Barra de tarefas:** com o FAH aberto, a rodinha do mouse sobre o ícone de um programa muda o volume dele. Cada janela com som próprio tem o seu nome e o seu volume. Vale para os que estão tocando e para os que já tocaram desde que o FAH abriu, mesmo pausados ou fora de foco. Dá para desligar em Ajustes.
- **Predefinições e atalhos** de teclado.
- **Passeio de boas-vindas:** na primeira vez, o FAH mostra o que cada aba faz. Dá para pular e para abrir de novo em Ajustes ou com F1.

## O que mudou da 1.4 para a 2.0

O FAH foi reescrito inteiro em Rust. O da 1.4, em C#, continua no histórico e em [Releases](https://github.com/finjackin1/FAH/releases/tag/v1.4.3).

- Não precisa mais de cabo virtual, nem do .NET, nem do WebView2.
- Não tem mais: alterar a voz, abaixar o resto, Estéreo+, "Só a minha voz" e a tela de backup.
- Os seus ajustes e predefinições continuam. Quem atualizou por dentro do FAH pode apagar as pastas `modulos` e `ui`, que sobraram da 1.4.

## Como usar

1. Baixe `FAH-win-x64.zip` em [Releases](https://github.com/finjackin1/FAH/releases).
2. Extraia a pasta onde quiser e abra `FAH.exe`. Não precisa instalar. O Windows pode alertar na primeira vez porque o programa não tem assinatura digital.
3. Pronto: o FAH procura os aparelhos, liga os que vai usar e desliga os mesmos ao fechar. Ele não instala cabos. Se achar o Virtual Audio Cable pago, usa sozinho. Os outros cabos não passam 7.1, então o som continua sem cabo; eles só servem para o microfone, quando a placa de som não dá conta.

Em uma pasta sem permissão de escrita, como `Arquivos de Programas`, os ajustes ficam em `%LOCALAPPDATA%\FAH`. Nas outras, ficam na pasta `usuario`, ao lado do programa.

## Requisitos

- Windows 10 versão 2004 ou mais novo, 64 bits, com DirectX 12. O Windows em ARM não é suportado.
- Opcional: o [Virtual Audio Cable](https://vac.muzychenko.net/en/), na versão paga (não a Lite), com `Cables` em 2 no painel dele. Um cabo leva o som, com 7.1, e o outro leva o microfone.

Ao fechar, o FAH devolve a saída padrão do Windows e desliga os cabos que ele ligou. Para desinstalar, abra e feche o FAH uma última vez e apague a pasta; se um cabo continuar sumido, ative-o de novo em Configurações > Sistema > Som.

## Como compilar

Precisa do [Rust](https://rustup.rs/) e do Visual Studio Build Tools, com a parte de C++. Na primeira vez, a compilação baixa as bibliotecas da internet.

```
compilar.bat
```

O programa sai em `dist`. Com uma pasta (`compilar.bat C:\saida`), sai também o `FAH-win-x64.zip`. Os testes rodam com `cargo test`.

## Licença

GPLv3, veja [LICENSE](LICENSE). Componentes de terceiros em [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt).

O FAH não tem ligação com os fabricantes de Virtual Audio Cable, VB-CABLE, Voicemeeter ou com o projeto AutoEq.
