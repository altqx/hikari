status-bar-status-bar = Barra de status

status-bar-1-line-selected = 1 linha selecionada

status-bar-lines-selected = { $arg1 } linhas selecionadas

status-bar-hidden = ({ $arg1 } ocultas)

status-bar-time-elapsed = Tempo decorrido: { $arg1 }

status-bar-video-zoom = Zoom do vídeo

status-bar-video-duration = Duração do vídeo

status-bar-frames-per-second = Quadros por segundo

status-bar-frames-per-second-average-of = Quadros por segundo (média de { $arg1 })

status-bar-subtitles-resolution = Resolução das legendas

status-bar-video-file-name = Nome do arquivo de vídeo

# The status bar's busy icon: how many background plugins are working
status-bar-plugin-s-working =
    { $count ->
        [0] 0 plugins em execução
        [one] { $count } plugin em execução
       *[other] { $count } plugins em execução
    }

# The status bar's video zoom; %1 is the percentage
status-bar-zoom = Zoom { $arg1 }

# A percentage in the status bar; %1 is a number
status-bar-text = { $arg1 }%

# The status bar's video size; %1 is the width × height
status-bar-video = Vídeo { $arg1 }

# The status bar's video size tooltip; %1 is the aspect ratio (4 : 3), %2 the shown size as a percentage
status-bar-video-resolution-aspect-ratio-shown = Resolução do vídeo, proporção { $arg1 }, exibido em { $arg2 }%

# The status bar's subtitles size (PlayResX × PlayResY); %1 is the width × height
status-bar-subtitles = Legendas { $arg1 }

# The status bar's frame rate; %1 is a number
status-bar-fps = { $arg1 } fps

# The status bar's video length; %1 is a time
status-bar-length = Duração { $arg1 }

status-bar-plugins-working = Plugins em execução

status-bar-stop = Parar

# The status bar's AI review count; clicking it shows the Review panel
status-bar-ai-changes-to-review =
    { $count ->
        [0] 0 alterações da IA para revisar
        [one] { $count } alteração da IA para revisar
       *[other] { $count } alterações da IA para revisar
    }
