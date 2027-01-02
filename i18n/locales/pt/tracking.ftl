tracking-line = Linha { $arg1 }

tracking-lines = Linhas { $arg1 }–{ $arg2 }

tracking-paste-the-power-pin-data = Cole os dados Power-Pin exportados do After Effects ou do Blender. Aplicar lê os quatro cantos de CC Power Pin.

tracking-this-isn-t-power-pin = Dados Power-Pin inválidos: nenhum canto de CC Power Pin foi encontrado.

tracking-select-the-lines-to-track = Selecione as linhas para rastrear.

tracking-the-data-has-frame-s-0ec48f10 =
    { $count ->
        [0] Os dados cobrem 0 quadros, mas a seleção cobre { $arg1 } ({ $arg2 }–{ $arg3 }). Selecione linhas que correspondam aos quadros rastreados.
        [one] Os dados cobrem { $count } quadro, mas a seleção cobre { $arg1 } ({ $arg2 }–{ $arg3 }). Selecione linhas que correspondam aos quadros rastreados.
       *[other] Os dados cobrem { $count } quadros, mas a seleção cobre { $arg1 } ({ $arg2 }–{ $arg3 }). Selecione linhas que correspondam aos quadros rastreados.
    }

tracking-no-selected-line-is-shown = Nenhuma linha selecionada está visível no quadro { $arg1 }.

tracking-lines-overlap-but-line-isn = As linhas selecionadas se sobrepõem, mas a linha { $arg1 } não está visível no quadro { $arg2 }. Escolha um quadro em que todas as linhas estejam visíveis ou aplique uma de cada vez.

tracking-tracked-at-but-the-video = Rastreado em { $arg1 } × { $arg2 }, enquanto o vídeo está em { $arg3 } × { $arg4 }. Os cantos serão redimensionados para caber.

tracking-frame-s-at-fps-tracked =
    { $count ->
        [0] 0 quadros a { $arg1 } fps, rastreado em { $arg2 } × { $arg3 }. Cobre os quadros { $arg4 }–{ $arg5 } da seleção.
        [one] { $count } quadro a { $arg1 } fps, rastreado em { $arg2 } × { $arg3 }. Cobre os quadros { $arg4 }–{ $arg5 } da seleção.
       *[other] { $count } quadros a { $arg1 } fps, rastreado em { $arg2 } × { $arg3 }. Cobre os quadros { $arg4 }–{ $arg5 } da seleção.
    }

tracking-frame-s-covers-the-selection =
    { $count ->
        [0] 0 quadros. Cobre os quadros { $arg1 }–{ $arg2 } da seleção.
        [one] { $count } quadro. Cobre os quadros { $arg1 }–{ $arg2 } da seleção.
       *[other] { $count } quadros. Cobre os quadros { $arg1 }–{ $arg2 } da seleção.
    }

tracking-a-line-can-t-be = Não foi possível rastrear uma linha: não dá para medir o texto ou o plano de perspectiva se dobra sobre si mesmo.

tracking-power-pin-data = Dados Power-Pin

tracking-relative-to-frame = Relativo ao quadro

tracking-of-video-frame = de { $arg1 } · quadro do vídeo { $arg2 }

tracking-origin = Origem

tracking-centre = Centro

tracking-no = Sem { $arg1 }

tracking-keep = Manter

tracking-fit-flat-lines-to-the = Ajustar linhas planas ao plano primeiro

tracking-move-clips-with-the-plane = Mover recortes com o plano

tracking-scale-outline-and-shadow = Escalonar contorno e sombra

tracking-the-plane-is-saved-with = O plano é salvo com cada linha, para a ferramenta Perspectiva e Derivar rastreamento de perspectiva.

tracking-frames-3b0f5b9f = { $arg1 } · quadros { $arg2 }–{ $arg3 }

tracking-the-lines-changed = Estas linhas mudaram depois de serem lidas.

tracking-the-lines-are-gone = Estas linhas não estão mais no documento.

tracking-the-video-changed = O vídeo mudou depois que estas linhas foram lidas.

tracking-the-lines-are-in-another-tab = Estas linhas estão em uma aba que não está visível.

tracking-read-the-lines-again = Ler as linhas novamente

tracking-use-the-selected-lines = Usar as linhas selecionadas

tracking-use-the-current-frame = Usar o quadro atual

tracking-the-video-is-on-no-frame = O vídeo não está em um quadro destas linhas.

tracking-applied-to-line-s =
    { $count ->
        [one] Aplicado a { $count } linha.
       *[other] Aplicado a { $count } linhas.
    }

tracking-apply = Aplicar

tracking-cancel = Cancelar

tracking-position = Posição

tracking-scale = Escala

tracking-rotation = Rotação

tracking-select-two-or-more-lines-4fb3b220 = Selecione pelo menos duas linhas consecutivas de quadro único.

tracking-line-isn-t-the-next = A linha { $arg1 } não continua a placa: cada linha precisa ocupar um quadro logo após a anterior, com o mesmo texto e camada.

tracking-line-is-animated-t-move = A linha { $arg1 } é animada (\t, \move, \fad ou karaokê). Apenas linhas estáticas quadro a quadro podem ser estendidas.

tracking-line-has-no-pos = A linha { $arg1 } não tem \pos.

tracking-the-video-has-fewer-than =
    { $count ->
        [0] O vídeo tem menos de 0 quadros antes da linha { $arg1 }.
        [one] O vídeo tem menos de { $count } quadro antes da linha { $arg1 }.
       *[other] O vídeo tem menos de { $count } quadros antes da linha { $arg1 }.
    }

tracking-the-lines-can-t-be = Não foi possível estender estas linhas.

tracking-paste-the-after-effects-keyframe = Cole os dados de quadros-chave do After Effects exportados do Mocha ou do Blender. Aplicar lê Posição, Escala e Rotação.

tracking-this-isn-t-motion-data-6850763b = Dados de movimento inválidos: nenhum quadro-chave de Posição, Escala e Rotação do After Effects foi encontrado.

tracking-the-data-starts-at-frame = Os dados começam no quadro { $arg1 }, após o fim da seleção. Escolha um quadro inicial anterior.

tracking-frame-s-of-data-for =
    { $count ->
        [0] 0 quadros de dados para { $arg1 } quadros: { $arg2 } extrapolados antes, { $arg3 } depois.
        [one] { $count } quadro de dados para { $arg1 } quadros: { $arg2 } extrapolados antes, { $arg3 } depois.
       *[other] { $count } quadros de dados para { $arg1 } quadros: { $arg2 } extrapolados antes, { $arg3 } depois.
    }

tracking-fits-poorly-at-the-start = { $arg1 } se ajusta mal no início; confira os quadros { $arg2 }–{ $arg3 }.

tracking-fits-poorly-at-the-end = { $arg1 } se ajusta mal no fim; confira os quadros { $arg2 }–{ $arg3 }.

tracking-the-data-has-frame-s-4298a4da =
    { $count ->
        [0] Os dados cobrem 0 quadros, mas a seleção cobre { $arg1 } ({ $arg2 }–{ $arg3 }). Selecione linhas que cubram os quadros rastreados ou ative a extrapolação.
        [one] Os dados cobrem { $count } quadro, mas a seleção cobre { $arg1 } ({ $arg2 }–{ $arg3 }). Selecione linhas que cubram os quadros rastreados ou ative a extrapolação.
       *[other] Os dados cobrem { $count } quadros, mas a seleção cobre { $arg1 } ({ $arg2 }–{ $arg3 }). Selecione linhas que cubram os quadros rastreados ou ative a extrapolação.
    }

tracking-paste-the-data-the-clips = Cole dados de rastreamento separados para os recortes.

tracking-this-isn-t-motion-data-a6dbd2ac = Dados de movimento inválidos.

tracking-the-clip-data-has-frame =
    { $count ->
        [0] Os dados de recorte têm 0 quadros; os dados de movimento têm { $arg1 }.
        [one] Os dados de recorte têm { $count } quadro; os dados de movimento têm { $arg1 }.
       *[other] Os dados de recorte têm { $count } quadros; os dados de movimento têm { $arg1 }.
    }

tracking-frame-s-moves-the-clips =
    { $count ->
        [0] 0 quadros. Move os recortes a partir do quadro { $arg1 }.
        [one] { $count } quadro. Move os recortes a partir do quadro { $arg1 }.
       *[other] { $count } quadros. Move os recortes a partir do quadro { $arg1 }.
    }

tracking-the-data-doesn-t-cover = Os dados não cobrem todos os quadros das linhas selecionadas.


tracking-no-selected-line-has-motion = Nenhuma linha selecionada tem dados de movimento para reverter.

tracking-open-a-video-first-motion = Abra um vídeo primeiro (os dados de movimento são por quadro).

tracking-select-two-or-more-lines-770875cd = Selecione pelo menos duas linhas quadro a quadro da mesma placa.

tracking-line-doesn-t-follow-on = A linha { $arg1 } não segue a linha anterior com o mesmo texto e camada.

tracking-line-has-no-pos-or = A linha { $arg1 } não tem \pos nem \move.

tracking-copied-frame-s-of-motion =
    { $count ->
        [0] 0 quadros de dados de movimento copiados
        [one] { $count } quadro de dados de movimento copiado
       *[other] { $count } quadros de dados de movimento copiados
    }

tracking-open-a-video-first-tracking = Abra um vídeo primeiro (os dados de rastreamento são por quadro).

tracking-select-the-lines-to-copy = Selecione as linhas para copiar.

tracking-line-overlaps-another-selected-line = A linha { $arg1 } se sobrepõe a outra linha selecionada. Copie uma placa de cada vez.

tracking-line-has-move-which-a = A linha { $arg1 } usa \move, que não é suportado em um rastreamento Power-Pin.

tracking-line-s-text-can-t = Não foi possível medir o texto na linha { $arg1 }.

tracking-copied-frame-s-of-power =
    { $count ->
        [0] 0 quadros de dados Power-Pin copiados
        [one] { $count } quadro de dados Power-Pin copiado
       *[other] { $count } quadros de dados Power-Pin copiados
    }

tracking-extrapolated-move-on-line-s =
    { $count ->
        [0] \move extrapolado em 0 linhas
        [one] \move extrapolado em { $count } linha
       *[other] \move extrapolado em { $count } linhas
    }

tracking-no-selected-line-has-a = Nenhuma linha selecionada tem uma tag \move temporizada.

tracking-fits-the-frames-of-the-track =
    { $count ->
        [0] Ajusta posição, escala e rotação nos 0 quadros dos dados de movimento (grau { $arg1 }, erro de { $arg2 } px).
        [one] Ajusta posição, escala e rotação no { $count } quadro dos dados de movimento (grau { $arg1 }, erro de { $arg2 } px).
       *[other] Ajusta posição, escala e rotação nos { $count } quadros dos dados de movimento (grau { $arg1 }, erro de { $arg2 } px).
    }

tracking-fits-position-scale-and-rotation =
    { $count ->
        [0] Ajusta posição, escala e rotação nas 0 linhas selecionadas (grau { $arg1 }, erro de { $arg2 } px).
        [one] Ajusta posição, escala e rotação na { $count } linha selecionada (grau { $arg1 }, erro de { $arg2 } px).
       *[other] Ajusta posição, escala e rotação nas { $count } linhas selecionadas (grau { $arg1 }, erro de { $arg2 } px).
    }

tracking-fits-poorly-error-check-the = { $arg1 } se ajusta mal (erro { $arg2 }); confira os novos quadros.

tracking-the-file-is-too-large = O arquivo é grande demais para ser dados de movimento.

tracking-could-not-read-the-file = Não foi possível ler o arquivo: { $arg1 }

tracking-paste = Colar

tracking-open-file = Abrir arquivo…

tracking-open-tracking-data = Abrir dados de rastreamento

tracking-tracking-data-txt = Dados de rastreamento (*.txt)

tracking-apply-motion-data = Aplicar dados de movimento

tracking-motion-data = Dados de movimento

tracking-clip-data = Dados de recorte

tracking-follow = Seguir

tracking-absolute = Absoluto

tracking-position-x = Posição X

tracking-position-y = Posição Y

tracking-outline = Contorno

tracking-shadow = Sombra

tracking-blur = Desfoque

tracking-blur-factor-percent = Fator de desfoque (%)

tracking-clips = Recortes

tracking-rect-clips = Recortes retangulares

tracking-vector-clips = Recortes vetoriais

tracking-rect-to-vector = Retangular para vetorial

tracking-clips-only = Apenas recortes

tracking-track-clips-with-other-data = Usar dados de rastreamento separados para os recortes

tracking-bake-transforms-and-fades = Fixar transformações e fades

tracking-one-line-with-and = Uma linha com { $arg1 } e { $arg2 }

tracking-extrapolate-past-the-data = Extrapolar além dos dados

tracking-data-starts-at-frame = Os dados começam no quadro

tracking-extend-tracked-lines = Estender linhas rastreadas

tracking-add = Adicionar

tracking-frames-to-add = Quadros a adicionar

tracking-frames-00d2b19d = quadros

tracking-before-the-first-line = antes da primeira linha

tracking-after-the-last-line = após a última linha

tracking-where-to-add-them = Onde adicioná-los

tracking-move-the-origin = Mover a origem ({ $arg1 })

tracking-extend = Estender

tracking-apply-power-pin-data = Aplicar dados Power-Pin
