status-bar-status-bar = Pasek stanu

status-bar-1-line-selected = Zaznaczono 1 linijkę

status-bar-lines-selected =
    { $arg1 ->
        [one] Zaznaczono { $arg1 } linijkę
        [few] Zaznaczono { $arg1 } linijki
       *[other] Zaznaczono { $arg1 } linijek
    }

status-bar-hidden = (ukryte: { $arg1 })

status-bar-time-elapsed = Upłynęło: { $arg1 }

status-bar-video-zoom = Powiększenie wideo

status-bar-video-duration = Czas trwania wideo

status-bar-frames-per-second = Klatki na sekundę

status-bar-frames-per-second-average-of = Klatki na sekundę (średnia z { $arg1 })

status-bar-subtitles-resolution = Rozdzielczość napisów

status-bar-video-file-name = Nazwa pliku wideo

# The status bar's busy icon: how many background plugins are working
status-bar-plugin-s-working =
    { $count ->
        [one] Działa { $count } wtyczka
        [few] Działają { $count } wtyczki
       *[other] Działa { $count } wtyczek
    }

# The status bar's video zoom; %1 is the percentage
status-bar-zoom = Powiększenie { $arg1 }

# A percentage in the status bar; %1 is a number
status-bar-text = { $arg1 }%

# The status bar's video size; %1 is the width × height
status-bar-video = Wideo { $arg1 }

# The status bar's video size tooltip; %1 is the aspect ratio (4 : 3), %2 the shown size as a percentage
status-bar-video-resolution-aspect-ratio-shown = Rozdzielczość wideo, proporcje obrazu { $arg1 }, wyświetlane w { $arg2 }%

# The status bar's subtitles size (PlayResX × PlayResY); %1 is the width × height
status-bar-subtitles = Napisy { $arg1 }

# The status bar's frame rate; %1 is a number
status-bar-fps = { $arg1 } fps

# The status bar's video length; %1 is a time
status-bar-length = Długość { $arg1 }

status-bar-plugins-working = Działające wtyczki

status-bar-stop = Zatrzymaj

# The status bar's AI review count; clicking it shows the Review panel
status-bar-ai-changes-to-review =
    { $count ->
        [one] { $count } zmiana AI do przejrzenia
        [few] { $count } zmiany AI do przejrzenia
       *[other] { $count } zmian AI do przejrzenia
    }
