# FAH em Rust

Equalizador, Som 3D para fone e microfone limpo para todo o som do Windows. É o [FAH](https://github.com/finjackin1/FAH) reescrito inteiro em Rust, motor e telas, num programa só.

O FAH recebe o som dos programas por um cabo virtual, aplica os ajustes e entrega na sua saída real. O mesmo vale para o microfone: ele limpa a sua voz e entrega para o Discord, jogos e outros programas por um segundo cabo virtual.

## O que ele faz

- **Equalizador** gráfico e paramétrico, com graves, agudos e limitador.
- **AutoEQ:** correções medidas para milhares de fones, a partir do projeto [AutoEq](https://github.com/jaakkopasanen/AutoEq).
- **Som 3D para fone:** coloca os canais que os jogos mandam (até 7.1) em volta de você, com medições de cabeça do SADIE II.
- **Microfone:** cancelamento de ruído com IA (DPDFNet), detecção de voz (Silero VAD), corte de tosse e espirro (rede própria, treinada para o FAH) e volume da voz acertado sozinho (AGC2 do WebRTC). O cancelamento descansa quando nenhum programa usa o microfone.
- **Mixer:** volume por programa e por aparelho, programa preso a um aparelho, cópia do som para outra saída e envio do som de um programa para o microfone.
- **Predefinições e atalhos** de teclado.

## O que muda em relação ao FAH original

- Um `FAH.exe` só, sem .NET e sem WebView2.
- Não tem: alterar a voz, abaixar o resto, Estéreo+, "Só a minha voz" e a tela de backup.
- Os ajustes ficam numa pasta própria. Só um dos dois FAH abre por vez.

## Como usar

1. Baixe `FAH-win-x64.zip` em [Releases](https://github.com/finjackin1/FAH-rust/releases).
2. Extraia a pasta onde quiser e abra `FAH.exe`. Não precisa instalar. O Windows pode alertar na primeira vez porque o programa não tem assinatura digital.
3. Se não houver cabo virtual, o FAH baixa e instala o VB-CABLE e pede para reiniciar o PC. Para o microfone ele também oferece o Virtual Audio Cable Lite, grátis.

Em uma pasta sem permissão de escrita, como `Arquivos de Programas`, os ajustes ficam em `%LOCALAPPDATA%\FAH-rust`. Nas outras, ficam na pasta `usuario`, ao lado do programa.

## Requisitos

- Windows 10 versão 2004 ou mais novo, 64 bits, com DirectX 12. O Windows em ARM não é suportado.
- Um cabo virtual:

| Cabo | Som | Som 7.1 dos jogos | Microfone |
|---|---|---|---|
| [Virtual Audio Cable](https://vac.muzychenko.net/) (pago, não o Lite) | Sim | Sim | Sim, com `Cables` em 2 no painel do VAC |
| [VB-CABLE](https://vb-audio.com/Cable/) | Sim | Não | Só com outro cabo instalado junto |
| [Virtual Audio Cable Lite](https://vac.muzychenko.net/) (grátis, uso doméstico) | Só se for o único | Não | Sim, junto com o VB-CABLE |
| [Voicemeeter](https://vb-audio.com/Voicemeeter/) | Sim | Não | Não |

Com um cabo que só passa estéreo, o Som 3D continua funcionando a partir do estéreo, e o FAH avisa na tela.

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
