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

grid-interpolate-across-lines = Interpoluj między wierszami…

grid-select-at-least-three-lines = Zaznacz co najmniej trzy wiersze: pierwszy, ostatni i wiersze między nimi.

grid-fills-the-lines-between-the = Wypełnia wiersze między pierwszym a ostatnim zaznaczonym wierszem wartościami tagów pośrednimi między ich wartościami

grid-swap-lines = Zamień linijki

grid-make-times-continuous = Ustaw czasy jako ciągłe

grid-with-the-previous-line = Z poprzednią linijką

grid-with-the-next-line = Z następną linijką

grid-convert-aegisub-folds-to-line = Konwertuj zwinięcia Aegisub na grupy linijek

grid-select-lines-visible-on-video = Zaznacz linijki widoczne na wideo

grid-translation-matching = Dopasowywanie tłumaczenia…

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
        [one] Pominięto { $count } zwinięcie: nakłada się na grupę linijek lub nie ma pary.
        [few] Pominięto { $count } zwinięcia: nakładają się na grupę linijek lub nie mają pary.
       *[other] Pominięto { $count } zwinięć: nakładają się na grupę linijek lub nie mają pary.
    }

grid-this-would-leave-lines-outside = Niektóre linijki znalazłyby się poza swoją grupą linijek

grid-nothing-was-changed = Nic nie zostało zmienione.

grid-this-would-break-the-line = To rozbiłoby grupę linijek “{ $arg1 }”.

grid-nothing-was-changed-remove-the = Nic nie zostało zmienione. Usuń grupę (jej linijka opisu zostanie usunięta) i spróbuj ponownie lub anuluj.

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

grid-left-margin = Margines lewy

grid-right-margin = Margines prawy

grid-vertical-margin = Margines pionowy

grid-effect = Efekt

grid-text-de40cea7 = Tekst

grid-text-without-tags = Tekst bez tagów

grid-text-into-original = Tekst do oryginału

grid-text-into-translation = Tekst do tłumaczenia

grid-start-tag-block = Początkowy blok tagów

grid-clip-clip-or-iclip = Przycięcie (\clip lub \iclip)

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

grid-generated-lines =
    { $count ->
        [one] { $count } wygenerowana linijka
        [few] { $count } wygenerowane linijki
       *[other] { $count } wygenerowanych linijek
    }

grid-folded = zwinięte

grid-unfolded = rozwinięte

grid-paste-the-clipboard-into-these-a30b0dbe = Wklej schowek do tych kolumn zaznaczonej linijki:

grid-paste-the-clipboard-into-these-bf955ccc = Wklej schowek do tych kolumn zaznaczonych linijek ({ $arg1 }):

grid-columns-to-copy-from-the-e239d240 = Kolumny do skopiowania z zaznaczonej linijki

grid-columns-to-copy-from-the-3dde3264 = Kolumny do skopiowania z zaznaczonych linijek ({ $arg1 })

grid-tags = Tagi

grid-paste-puts-each-tag-into = Wklejanie umieszcza każdy tag w bloku początkowym, zastępując ten sam tag.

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

grid-frames-need-a-video = Klatki wymagają wideo.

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
