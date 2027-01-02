grid-grid = Lista napisów

grid-editing = Edycja: { $arg1 }

grid-no-document-open = Brak otwartego dokumentu

grid-bake-animations = Utrwal animacje

grid-show-subtitles-preview = Pokaż podgląd napisów

grid-filtering = Filtrowanie

grid-filter-after-loading-subtitles = Filtruj po wczytaniu napisów

grid-reverse-filtering = Filtrowanie odwrócone

grid-do-not-reset-previous-filtering = Nie resetuj wcześniejszego filtrowania

grid-hide-lines-with-styles = Ukryj linijki ze stylami

grid-start-time = Czas początkowy

grid-style = Styl

grid-filter-hides-selected-lines = Filtr ukrywa zaznaczone linijki

grid-hide-comments = Ukryj komentarze

grid-show-unconfirmed = Pokaż niepewne

grid-show-untranslated = Pokaż nieprzetłumaczone

grid-filter = Filtruj

grid-turn-off-filtering = Wyłącz filtrowanie

grid-ignore-filtering-in-some-actions = Ignoruj filtrowanie przy niektórych akcjach

grid-hide-empty-columns = Ukryj puste kolumny

grid-reset-column-widths = Resetuj szerokości kolumn

grid-copy-columns = Kopiuj kolumny

grid-paste-columns = Wklej kolumny

grid-select-a-line-first = Najpierw zaznacz co najmniej jedną linijkę

grid-the-clipboard-has-no-text = W schowku nie ma tekstu do wklejenia

grid-delete-text = Usuń tekst

grid-before = Przed

grid-after = Po

grid-before-at-video-time = Przed, z czasem wideo

grid-after-at-video-time = Po, z czasem wideo

grid-before-at-video-frame-time = Przed, z czasem klatki wideo

grid-after-at-video-frame-time = Po, z czasem klatki wideo

grid-duplicate-line-s =
    { $count ->
        [one] Duplikuj linijkę
        [few] Duplikuj { $count } linijki
       *[other] Duplikuj { $count } linijek
    }

grid-paste-special = Wklej specjalnie

grid-paste-translation-from-a-file = Wklej tłumaczenie z pliku…

grid-join = Złącz

grid-keep-first = Zostaw pierwszą

grid-keep-last = Zostaw ostatnią

grid-split = Podziel

grid-at-video-time = W czasie wideo

grid-into-frames = Na klatki

grid-into-characters = Na znaki

grid-into-words = Na słowa

grid-by-wraps = Według łamań wierszy

grid-typesetting = Typesetting

grid-interpolate-across-lines = Interpoluj między linijkami…

grid-select-at-least-three-lines = Zaznacz co najmniej trzy linijki: pierwszą, ostatnią i linijki między nimi.

grid-fills-the-lines-between-the = Interpoluje wartości tagów na linijkach między pierwszą a ostatnią zaznaczoną linijką

grid-swap-lines = Zamień linijki

grid-make-times-continuous = Ustaw czasy jako ciągłe

grid-with-the-previous-line = Z poprzednią linijką

grid-with-the-next-line = Z następną linijką

grid-convert-aegisub-folds-to-line = Konwertuj zwinięcia Aegisub na grupy linijek

grid-select-lines-visible-on-video = Zaznacz linijki widoczne na wideo

grid-translation-matching = Dopasowywanie tłumaczenia

grid-delete-line-s =
    { $count ->
        [one] Usuń linijkę
        [few] Usuń { $count } linijki
       *[other] Usuń { $count } linijek
    }

grid-no-lines-match-the-filter = Brak linijek pasujących do filtra

# %1 is the translated lines; %n all the lines that aren't comments.
grid-of-line-s-translated =
    { $count ->
        [one] Przetłumaczono { $arg1 } z { $count } linijki
        [few] Przetłumaczono { $arg1 } z { $count } linijek
       *[other] Przetłumaczono { $arg1 } z { $count } linijek
    }

grid-line-group-description = Opis grupy linijek

grid-rename = Zmień nazwę

grid-add-description = Dodaj opis

grid-aegisub-folds = Zwinięcia Aegisub

grid-this-file-has-aegisub-folds =
    { $count ->
        [one] Ten plik ma { $count } zwinięcie Aegisub.
        [few] Ten plik ma { $count } zwinięcia Aegisub.
       *[other] Ten plik ma { $count } zwinięć Aegisub.
    }

grid-convert-to-line-groups = Konwertuj na grupy linijek

grid-aegisub-folds-became-line-groups =
    { $count ->
        [one] { $count } zwinięcie Aegisub stało się grupą linijek.
        [few] { $count } zwinięcia Aegisub stały się grupami linijek.
       *[other] { $count } zwinięć Aegisub stało się grupami linijek.
    }

grid-folds-were-skipped-they-overlap =
    { $count ->
        [one] Pominięto { $count } zwinięcie, ponieważ nakłada się na grupę linijek lub nie ma pary.
        [few] Pominięto { $count } zwinięcia, ponieważ nakładają się na grupę linijek lub nie mają pary.
       *[other] Pominięto { $count } zwinięć, ponieważ nakładają się na grupę linijek lub nie mają pary.
    }

grid-this-would-leave-lines-outside = Pozostawiłoby to linijki poza ich grupą linijek

grid-nothing-was-changed = Nic nie zostało zmienione.

grid-this-would-break-the-line = To rozbiłoby grupę linijek „{ $arg1 }”.

grid-nothing-was-changed-remove-the = Nic nie zostało zmienione. Usunięcie grupy usuwa jej linijkę opisu. Usuń ją i spróbuj ponownie lub anuluj.

grid-cancel = Anuluj

grid-line-group = Grupa linijek

grid-columns = Kolumny

grid-add-selected-line-s =
    { $count ->
        [one] Dodaj zaznaczoną linijkę
        [few] Dodaj { $count } zaznaczone linijki
       *[other] Dodaj { $count } zaznaczonych linijek
    }

grid-copy-line-group = Kopiuj grupę linijek

grid-select-the-group-s-lines = Zaznacz linijki grupy

grid-change-description = Zmień opis…

grid-ungroup = Rozgrupuj

grid-insert = Wstaw

grid-make-line-group = Utwórz grupę linijek

grid-cut = Wytnij

grid-remove-group = Usuń grupę

grid-subtitle-lines = Linijki napisów

grid-line = Linijka { $arg1 }

# disambiguation: A plugin's mark on a Grid row: the plugin's name, then what the mark means
grid-text-9c9b054a = { $arg1 }: { $arg2 }

grid-layer = Warstwa

grid-end-time = Czas końcowy

grid-actor = Aktor

grid-speaker = Mówca

grid-left-margin = Margines lewy

grid-right-margin = Margines prawy

grid-vertical-margin = Margines pionowy

grid-effect = Efekt

# A Line's place in the work, a column of .hss files with the five values below
grid-status = Status

grid-status-draft = Szkic

grid-status-translated = Przetłumaczona

grid-status-edited = Po korekcie

grid-status-checked = Sprawdzona

grid-status-final = Gotowa

# The menu with a line's speaker, status, forced and sound description marks, in .hss files
grid-line-details = Szczegóły linijki

grid-set-style = Ustaw styl

grid-set-style-ask = Ustaw styl…

grid-show-notes = Pokaż notatki

grid-speaker-ask = Mówca…

grid-line-speaker = Kto wypowiada zaznaczone linijki

grid-new-speaker = Nowy mówca…

grid-uses-the-actor = Używa aktora

# A subtitle that is shown even with subtitles turned off
grid-forced = Wymuszona

# A line that describes a sound, for viewers who can't hear it
grid-sound-description = Opis dźwięku

grid-show-only = Pokaż tylko

grid-show-all-lines = Pokaż wszystkie linijki

# $values: the statuses that are shown, such as "Draft, Edited"
grid-shown-statuses = Status: { $values }

# $values: the speakers whose lines are shown
grid-shown-speakers = Mówca: { $values }

# $filter: one of the two texts above
grid-stop-showing-only = Wyłącz „{ $filter }”

# The kanji line of a karaoke block, before its style's name
grid-karaoke-kanji = Kanji

grid-text-de40cea7 = Tekst

grid-text-without-tags = Tekst bez tagów

grid-text-into-original = Tekst do oryginału

grid-text-into-translation = Tekst do tłumaczenia

grid-start-tag-block = Początkowy blok tagów

grid-clip-clip-or-iclip = Wycinek (\clip lub \iclip)

grid-only-these-tags = Tylko te tagi

grid-changed = zmieniona

grid-changed-saved = zmieniona, zapisana

grid-unconfirmed = niepewna

grid-bookmarked = z zakładką

grid-qc-note-s =
    { $count ->
        [one] { $count } notatka QC
        [few] { $count } notatki QC
       *[other] { $count } notatek QC
    }

grid-note-s =
    { $count ->
        [one] { $count } notatka
        [few] { $count } notatki
       *[other] { $count } notatek
    }

# Said for a line that belongs to an included file
grid-read-only = tylko do odczytu

grid-marked-by = oznaczone przez { $arg1 }

grid-uncommitted = niezatwierdzona

grid-runs-not-placed = niewstawione fragmenty

grid-selected-hidden =
    { $count ->
        [one] { $count } zaznaczona, ukryte: { $arg1 }
        [few] { $count } zaznaczone, ukryte: { $arg1 }
       *[other] { $count } zaznaczonych, ukryte: { $arg1 }
    }

grid-selected =
    { $count ->
        [one] { $count } zaznaczona
        [few] { $count } zaznaczone
       *[other] { $count } zaznaczonych
    }

grid-original-text = Tekst oryginalny

grid-l = W.

grid-start = Początek

grid-end = Koniec

grid-left = M.L.

grid-right = M.P.

grid-vert = M.Pi.

grid-cps = ZNS

grid-wraps = Łamania

grid-translation = Tekst tłumaczenia

grid-characters-per-second = Znaki na sekundę

grid-line-wraps = Łamania wierszy

grid-fold-generated-lines = Zwijaj wygenerowane linijki

# A switch in the Grid's header, on while the lines that templates, graphs and effects make are shown
grid-show-generated-lines = Pokaż wygenerowane linijki

grid-generated-lines =
    { $count ->
        [one] { $count } wygenerowana linijka
        [few] { $count } wygenerowane linijki
       *[other] { $count } wygenerowanych linijek
    }

# In the Text cell of a generated line that has no words
grid-drawing = Rysunek

grid-folded = zwinięte

grid-unfolded = rozwinięte

grid-paste-the-clipboard-into-these-a30b0dbe = Wklej do tych kolumn zaznaczonej linijki

grid-paste-the-clipboard-into-these-bf955ccc = Wklej do tych kolumn { $arg1 } zaznaczonych linijek

grid-columns-to-copy-from-the-e239d240 = Kolumny do skopiowania z zaznaczonej linijki

grid-columns-to-copy-from-the-3dde3264 = Kolumny do skopiowania z { $arg1 } zaznaczonych linijek

grid-tags = Tagi

grid-paste-puts-each-tag-into = Wklejanie umieszcza każdy tag w bloku początkowym i zastępuje istniejący tag tego samego rodzaju.

grid-select-all = Zaznacz wszystko

grid-none = Brak

grid-paste = Wklej

grid-copy = Kopiuj

grid-at-tag-blocks = Na blokach tagów

grid-every-n-frames-or-seconds = Co N klatek lub sekund…

grid-split-every = Dziel co

grid-every = Co

grid-piece-length = Długość części

grid-frames = Klatki

grid-seconds = Sekundy

grid-unit = Jednostka

grid-frames-need-a-video = Wymaga otwartego wideo.

grid-no-line-is-longer-than-a-piece = Żadna zaznaczona linijka nie jest dłuższa niż jeden fragment.

grid-save-audio-of-selected-lines = Zapisz audio zaznaczonych linijek…

grid-snap-to-the-scene = Przyklej do sceny

grid-error-s =
    { $count ->
        [one] { $count } błąd
        [few] { $count } błędy
       *[other] { $count } błędów
    }

grid-warning-s =
    { $count ->
        [one] { $count } ostrzeżenie
        [few] { $count } ostrzeżenia
       *[other] { $count } ostrzeżeń
    }

grid-info =
    { $count ->
        [one] { $count } informacja
        [few] { $count } informacje
       *[other] { $count } informacji
    }

grid-hint-s =
    { $count ->
        [one] { $count } wskazówka
        [few] { $count } wskazówki
       *[other] { $count } wskazówek
    }

# disambiguation: A Grid row's problems: how many, then of each severity
grid-problem-s-cd0372f4 =
    { $count ->
        [one] { $count } problem: { $arg1 }
        [few] { $count } problemy: { $arg1 }
       *[other] { $count } problemów: { $arg1 }
    }

grid-filter-the-grid = Filtruj listę napisów

grid-move-lines-up = Przenieś linijki w górę

grid-move-lines-down = Przenieś linijki w dół

grid-delete-text-keep-tags = Usuń tekst, zachowaj tagi

# Status bar after the Cycle tags in the Grid shortcut; the mode is View › Tags in the Grid's row
grid-tags-in-the-grid-show = Tagi na liście napisów: Pokaż

# Status bar after the Cycle tags in the Grid shortcut; the mode is View › Tags in the Grid's row
grid-tags-in-the-grid-replace = Tagi na liście napisów: Zastąp symbolem

# Status bar after the Cycle tags in the Grid shortcut; the mode is View › Tags in the Grid's row
grid-tags-in-the-grid-hide = Tagi na liście napisów: Ukryj

grid-as-karaoke = Jako karaoke

grid-by-karaoke-syllables = Według sylab karaoke

grid-keep-layout = Zachowaj układ

grid-open-a-subtitle-file-to-start = Otwórz plik napisów, aby rozpocząć edycję.

grid-clear-or-adjust-the-active-filter = Wyczyść lub dostosuj aktywny filtr, aby wyświetlić linijki.

# $name is a branch, a tag or a commit
grid-marks-since = Znaczniki: { $name }
grid-stop-marks-since = Oznaczaj zmiany od ostatniego commitu zamiast { $name }

# At the end of a line in a .hss while its template, graph or effect runs
grid-making-lines = Generowanie…

# At the end of a line in a .hss after the user stopped its template, graph or effect
grid-stopped-making-lines = Zatrzymano

# At the end of a line in a .hss: how many lines were made from it, and what made them, as in “52 · template syl”
grid-made-lines = { $count } · { $by }

# At the end of a line in a .hss when no lines could be made from it. $reason is a short sentence
grid-couldnt-make-lines = ! { $reason }

# Tooltip of a line's generated lines after their eye was closed
grid-hidden-in-the-preview = Ukryte na podglądzie; nadal uwzględniane w eksporcie

# In the menu of a generated line that was changed by hand
grid-undo-this-change = Cofnij tę zmianę

# What made lines, after their number. $class is a template keyword such as “syl”
grid-made-by-template = szablon { $class }

grid-made-by-graph = graf { $name }

grid-made-by-gradient = gradient

grid-made-by-layers = warstwy

grid-made-by-frames = klatki

grid-made-by-motion = ruch

grid-ask-ai-about-selection = Zapytaj AI o zaznaczenie…
