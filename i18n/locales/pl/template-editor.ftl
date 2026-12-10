template-editor-template-editor = Edytor szablonów

# A time a template took: %1 milliseconds
template-editor-ms = { $arg1 } ms

# A time a template took: %1 seconds
template-editor-s = { $arg1 } s

template-editor-preview-on-the-video = Podgląd na wideo

template-editor-the-karaoke-templater-runs-on = Templater karaoke działa na otwartym pliku napisów, gdy wbudowany Karaoke Templater jest wczytany.

template-editor-new = Nowy

template-editor-line-baa1bbac = Linijka { $arg1 }, { $arg2 }

template-editor-apply-templates = Zastosuj szablony

template-editor-in-this-file-1-template = W tym pliku 1 szablon uruchamia kod Lua.

# Details of the Lua trust bar over the Template editor: "In this file, 3 templates run Lua code."
template-editor-in-this-file-templates-run = W tym pliku szablony ({ $arg1 }) uruchamiają kod Lua.

# While the templates are applied: %1 how far the run is, in percent
template-editor-applying-templates-bdfe0949 = Stosowanie szablonów · { $arg1 } %

template-editor-applying-templates-cd254d64 = Stosowanie szablonów…

template-editor-stop = Zatrzymaj

template-editor-show-the-line = Pokaż linijkę

template-editor-details = Szczegóły

template-editor-no-templates-in-this-file = Ten plik nie ma szablonów

template-editor-new-template = Nowy szablon

template-editor-from-a-preset-5e9ce4ba = Z presetu…

template-editor-templates-turn-karaoke-lines-into = Po zastosowaniu szablony zamieniają linijki karaoke na linijki efektów.

template-editor-problem = Problem

template-editor-line-bd5a424b = Linijka { $arg1 }

template-editor-effect = Efekt

template-editor-choose-what-the-template-runs = Wybierz, dla czego działa szablon

template-editor-style = Styl

template-editor-layer = Warstwa

template-editor-template-text = Tekst szablonu

template-editor-in = { $arg1 }, w { $arg2 }: { $arg3 }

template-editor-inserts-a-variable = wstawia zmienną,

template-editor-starts-a-lua-expression-both = zaczyna wyrażenie Lua. Oba otwierają listę pasujących elementów.

template-editor-preview = Podgląd

template-editor-kept-from-the-last-run = Z ostatniego udanego uruchomienia

template-editor-no-templates-yet-add-one = Nie ma jeszcze szablonów. Dodaj szablon przyciskiem Nowy, aby zobaczyć tu jego podgląd.

template-editor-these-templates-made-the-active = Te szablony utworzyły aktywną linijkę bez linijki karaoke. Zastosuj je do całego pliku, aby zobaczyć podgląd.

# The preview's column: the Line's layer
template-editor-l = W

template-editor-start = Początek

template-editor-end = Koniec

template-editor-text-4c8f9839 = Tekst

template-editor-apply-is-off-while-a = Przycisk Zastosuj jest nieaktywny, dopóki któryś szablon ma problem.

# After an Apply with problems: %n the Lines written, %1 the karaoke Lines they came from ("1 karaoke line", "%n karaoke lines")
template-editor-applied-with-problems-lines-from =
    { $count ->
        [one] Zastosowano z problemami: { $count } wygenerowana linijka (źródło: { $arg1 }); problemy są wymienione w dzienniku. Cofnij usuwa ją jednym krokiem.
        [few] Zastosowano z problemami: { $count } wygenerowane linijki (źródło: { $arg1 }); problemy są wymienione w dzienniku. Cofnij usuwa je jednym krokiem.
       *[other] Zastosowano z problemami: { $count } wygenerowanych linijek (źródło: { $arg1 }); problemy są wymienione w dzienniku. Cofnij usuwa je jednym krokiem.
    }

# After Apply: %n the Lines written, %1 the karaoke Lines they came from ("1 karaoke line", "%n karaoke lines"), %2 the run's time
template-editor-applied-lines-from-in-s =
    { $count ->
        [one] Zastosowano: { $count } wygenerowana linijka (źródło: { $arg1 }) w { $arg2 } s. Cofnij usuwa ją jednym krokiem.
        [few] Zastosowano: { $count } wygenerowane linijki (źródło: { $arg1 }) w { $arg2 } s. Cofnij usuwa je jednym krokiem.
       *[other] Zastosowano: { $count } wygenerowanych linijek (źródło: { $arg1 }) w { $arg2 } s. Cofnij usuwa je jednym krokiem.
    }

template-editor-changes-not-applied = Zmiany niezastosowane

template-editor-template-for-each-syllable = Szablon dla każdej sylaby

template-editor-template-for-each-character = Szablon dla każdego znaku

template-editor-template-for-each-furigana-syllable = Szablon dla każdej sylaby furigany

template-editor-code-run-once = Kod uruchamiany raz

template-editor-code-for-each-syllable = Kod dla każdej sylaby

template-editor-code-for-each-furigana-syllable = Kod dla każdej sylaby furigany

template-editor-from-a-preset-078db356 = Z presetu

template-editor-1-line = 1 linijka

template-editor-lines =
    { $count ->
        [one] { $count } linijka
        [few] { $count } linijki
       *[other] { $count } linijek
    }

template-editor-loop-the-line = Zapętl linijkę

# The Template editor's counts: "2 template lines · 1 code line · 18 karaoke lines"
template-editor-1-template-line = 1 linijka szablonu

template-editor-template-lines =
    { $count ->
        [one] { $count } linijka szablonu
        [few] { $count } linijki szablonu
       *[other] { $count } linijek szablonu
    }

template-editor-1-code-line = 1 linijka kodu

template-editor-code-lines =
    { $count ->
        [one] { $count } linijka kodu
        [few] { $count } linijki kodu
       *[other] { $count } linijek kodu
    }

template-editor-1-karaoke-line = 1 linijka karaoke

template-editor-karaoke-lines =
    { $count ->
        [one] { $count } linijka karaoke
        [few] { $count } linijki karaoke
       *[other] { $count } linijek karaoke
    }

template-editor-code-line = Linijka kodu: { $arg1 }

template-editor-template-line = Linijka szablonu: { $arg1 }

template-editor-preview-on-line = Podgląd na linijce { $arg1 }

template-editor-select-a-karaoke-line-to = Zaznacz linijkę karaoke, aby zobaczyć na niej podgląd szablonów.

template-editor-running-the-templates-on-line = Uruchamianie szablonów na linijce { $arg1 }…

template-editor-no-preview-of-line-the = Brak podglądu linijki { $arg1 }: szablony przerwały działanie z powodu problemu.

template-editor-line-changed-since-the-last = Linijka { $arg1 } zmieniła się od ostatniego zastosowania; wygenerowane linijki są nieaktualne.

template-editor-template-lines-changed-since-the =
    { $count ->
        [one] { $count } linijka szablonu zmieniła się od ostatniego zastosowania; wygenerowane linijki są nieaktualne.
        [few] { $count } linijki szablonu zmieniły się od ostatniego zastosowania; wygenerowane linijki są nieaktualne.
       *[other] { $count } linijek szablonu zmieniło się od ostatniego zastosowania; wygenerowane linijki są nieaktualne.
    }

template-editor-apply-to-every-karaoke-line = Zastosuj do wszystkich linijek karaoke

template-editor-apply-to-the-selected-lines = Zastosuj do zaznaczonych linijek

template-editor-template-for-each-line = Szablon dla każdej linijki

template-editor-template-before-each-line = Szablon przed każdą linijką

template-editor-code-for-each-line = Kod dla każdej linijki

template-editor-nothing-runs-until-you-trust = Nic nie zostanie uruchomione, dopóki nie zaufasz kodowi Lua w pliku: wybierz Podgląd na pasku powyżej.

template-editor-the-new-line-goes-above = Nowa linijka trafia nad pierwszą linijkę karaoke i dostaje jej styl.

template-editor-once = Raz

template-editor-line-15bb50bf = Linijka

template-editor-syllable = Sylaba

template-editor-furigana-syllable = Sylaba furigany

template-editor-line-before-its-syllables = Linijka, przed jej sylabami

template-editor-character = Znak

template-editor-skip-blank-syllables = Pomijaj puste sylaby

template-editor-every-style-not-only = Wszystkie style, nie tylko { $arg1 }

template-editor-repeat = Powtarzaj

template-editor-keep-the-line-s-override = Zachowuj tagi linijki

template-editor-the-effect-text-keeps-the = Tekst efektu zachowuje standardową składnię szablonów; ta lista tylko wpisuje go za ciebie.

# The variables list's title: their values on the current Line's first syllable
template-editor-syllable-variables-values-for-line = Zmienne sylab · wartości dla linijki { $arg1 }, sylaba 1

template-editor-only-syllables-marked-with-an = Tylko sylaby oznaczone efektem

template-editor-no-text-tags-only = Bez tekstu, tylko tagi

template-editor-runs-for-each = Działa dla

template-editor-modifiers = Modyfikatory

template-editor-template-functions = Funkcje szablonów

template-editor-syllable-variables = Zmienne sylab

template-editor-choose = wybierz ·

template-editor-enter = Enter

template-editor-insert = wstaw ·

template-editor-esc = Esc

template-editor-close = zamknij

# Over the video: the Template editor's preview of Line %1, %2 "not applied" or "last run that worked"
template-editor-b-preview-b-line = <b>Podgląd</b> · linijka { $arg1 } · { $arg2 }

template-editor-last-run-that-worked = ostatnie udane uruchomienie

template-editor-not-applied = nie zastosowano

template-editor-classic-fill = Klasyczne wypełnienie

template-editor-staggered-fade = Kaskadowe pojawianie

template-editor-syllables-fade-in-one-after = Sylaby pojawiają się jedna po drugiej, rozświetlają się podczas śpiewania i znikają razem.

template-editor-colour-sweep = Przejście koloru

template-editor-a-second-colour-wipes-across = Drugi kolor przesuwa się po każdej sylabie od lewej do prawej, gdy jest śpiewana.

template-editor-scale-pop = Powiększenie

template-editor-each-syllable-swells-as-it = Każda sylaba powiększa się podczas śpiewania i wraca do rozmiaru ze swojego stylu w kolorze zaśpiewanym.

template-editor-bounce = Podskok

template-editor-each-syllable-hops-up-and = Każda sylaba podskakuje i opada podczas śpiewania.

template-editor-glow = Poświata

template-editor-a-soft-halo-flares-behind = Za każdą śpiewaną sylabą rozbłyska miękka poświata, która potem gaśnie.

template-editor-sparkles = Iskierki

template-editor-small-sparks-scatter-from-each = Z każdej śpiewanej sylaby rozsypują się drobne iskry.

template-editor-echo = Echo

template-editor-a-copy-of-each-syllable = Kopia każdej śpiewanej sylaby rośnie i zanika.

template-editor-falling-letters = Spadające litery

template-editor-letters-drop-into-place-one = Litery opadają na miejsce jedna po drugiej, a potem rozświetlają się sylaba po sylabie.

template-editor-colour-per-line = Kolor dla każdej linijki

# Template variables' descriptions in the template editor's list (karaoke templater docs)
template-editor-syllable-start-from-the-line = początek sylaby, od początku linijki (ms)

template-editor-syllable-end-from-the-line = koniec sylaby, od początku linijki (ms)

template-editor-middle-of-the-syllable-from = środek sylaby, od początku linijki (ms)

template-editor-number-of-the-syllable-in = numer sylaby w linijce, od 1 (0: tekst przed pierwszym \k)

template-editor-the-line-s-layer = warstwa linijki

template-editor-middle-of-the-line-from = środek linijki, od początku wideo (ms)

template-editor-the-line-s-style = styl linijki

template-editor-the-line-s-actor = aktor linijki

template-editor-number-of-syllables-in-the = liczba sylab w linijce

template-editor-index-of-the-line-in = indeks linijki w pliku, licząc poprzedzające ją wpisy Script Info i stylów

template-editor-x-of-the-line-s-f443a2eb = x lewej krawędzi linijki (px)

template-editor-x-of-the-line-s-f59bd641 = x środka linijki (px)

template-editor-x-of-the-line-s-007b8aff = x prawej krawędzi linijki (px)

template-editor-width-of-the-line-px = szerokość linijki (px)

template-editor-y-of-the-line-s-0ad5f982 = y górnej krawędzi linijki (px)

template-editor-y-of-the-line-s-efa9ac1c = y środka linijki (px)

template-editor-y-of-the-line-s-3fc78a24 = y dolnej krawędzi linijki (px)

template-editor-height-of-the-line-px = wysokość linijki (px)

template-editor-skdur-the-line-s-duration = skdur; w szablonie pre-line czas trwania linijki w centysekundach

template-editor-smid-from-the-line-s = smid, od początku linijki; w szablonie pre-line lmid, od początku wideo (ms)

template-editor-sets-the-generated-line-s-d90394db = ustawia czas wygenerowanej linijki, zależnie od trybu

template-editor-sets-the-generated-line-s-86620c25 = ustawia warstwę wygenerowanej linijki

template-editor-sets-the-generated-line-s-601924ce = ustawia styl wygenerowanej linijki

template-editor-the-line-being-generated = generowana linijka

template-editor-the-karaoke-line = linijka karaoke

template-editor-lines-take-turns-through-a = Linijki po kolei dostają kolory wypełnienia z krótkiej palety, według miejsca w pliku.

template-editor-the-karaoke-fills-from-left = Karaoke wypełnia się od lewej do prawej, pojawiając się razem z linijką i znikając po niej.

template-editor-syllable-duration-ms = czas trwania sylaby (ms)

template-editor-syllable-duration-in-centiseconds = czas trwania sylaby w centysekundach

template-editor-x-of-the-syllable-s-a4e9491a = x lewej krawędzi sylaby (px)

template-editor-x-of-the-syllable-s-18d7f58a = x środka sylaby (px)

template-editor-x-of-the-syllable-s-9e853d22 = x prawej krawędzi sylaby (px)

template-editor-width-of-the-syllable-px = szerokość sylaby (px)

template-editor-y-of-the-syllable-s-aa9af98c = y górnej krawędzi sylaby (px)

template-editor-y-of-the-syllable-s-35aeb1c4 = y środka sylaby (px)

template-editor-y-of-the-syllable-s-88535f24 = y dolnej krawędzi sylaby (px)

template-editor-height-of-the-syllable-px = wysokość sylaby (px)

template-editor-syllable-position-for-pos-by = pozycja sylaby dla \pos, zależnie od wyrównania

template-editor-line-start-from-the-video = Początek linijki, od początku wideo (ms)

template-editor-line-end-from-the-video = Koniec linijki, od początku wideo (ms)

template-editor-line-duration-ms = Czas trwania linijki (ms)

template-editor-left-margin = margines lewy

template-editor-right-margin = margines prawy

template-editor-vertical-margin = margines pionowy

template-editor-top-margin = margines górny

template-editor-bottom-margin = margines dolny

template-editor-line-position-for-pos-by = Pozycja linijki dla \pos, zależnie od wyrównania

template-editor-sstart-lstart-in-a-pre = sstart; w szablonie pre-line lstart

template-editor-send-lend-in-a-pre = send; w szablonie pre-line lend

template-editor-sdur-ldur-in-a-pre = sdur; w szablonie pre-line ldur (ms)

template-editor-si-li-in-a-pre = si; w szablonie pre-line li

template-editor-sleft-lleft-in-a-pre = sleft; w szablonie pre-line lleft

template-editor-scenter-lcenter-in-a-pre = scenter; w szablonie pre-line lcenter

template-editor-sright-lright-in-a-pre = sright; w szablonie pre-line lright

template-editor-swidth-lwidth-in-a-pre = swidth; w szablonie pre-line lwidth

template-editor-stop-ltop-in-a-pre = stop; w szablonie pre-line ltop

template-editor-smiddle-lmiddle-in-a-pre = smiddle; w szablonie pre-line lmiddle

template-editor-sbottom-lbottom-in-a-pre = sbottom; w szablonie pre-line lbottom

template-editor-sheight-lheight-in-a-pre = sheight; w szablonie pre-line lheight

template-editor-sx-lx-in-a-pre = sx; w szablonie pre-line lx

template-editor-sy-ly-in-a-pre = sy; w szablonie pre-line ly

template-editor-runs-the-template-this-many = uruchamia szablon podaną liczbę razy

template-editor-sets-the-loop-s-counter = ustawia licznik i liczbę powtórzeń pętli

template-editor-keeps-a-value-for-recall = zapamiętuje wartość dla recall i ją zwraca

template-editor-keeps-a-value-when-the = zapamiętuje wartość, gdy warunek jest spełniony

template-editor-a-value-kept-by-remember = wartość zapamiętana przez remember

template-editor-the-loop-s-counter-from = licznik pętli, od 1

template-editor-the-loop-s-count = liczba powtórzeń pętli

template-editor-the-syllable = sylaba

template-editor-the-syllable-a-furigana-part = sylaba, nad którą jest część furigany

template-editor-the-script-s-resolution-and = rozdzielczość i właściwości skryptu

template-editor-lua-s-math-library = biblioteka math języka Lua

template-editor-lua-s-string-library = biblioteka string języka Lua

template-editor-every-global-karaskel-s-included = wszystkie zmienne globalne, w tym te z karaskel

template-editor-line-45925605 = { $arg1 }, wiersz { $arg2 }: { $arg3 }

# Where a template stopped: %1 the template's Effect, %2 Lua's message
template-editor-text-ead9191f = { $arg1 }: { $arg2 }

template-editor-templates-applied-with-problems-and =
    { $count ->
        [one] Zastosowano szablony z problemami: { $arg1 } (i jeszcze { $count } problem).
        [few] Zastosowano szablony z problemami: { $arg1 } (i jeszcze { $count } problemy).
       *[other] Zastosowano szablony z problemami: { $arg1 } (i jeszcze { $count } problemów).
    }

template-editor-templates-applied-with-problems = Zastosowano szablony z problemami: { $arg1 }.

template-editor-templates-not-applied = Nie zastosowano szablonów: { $arg1 }.

template-editor-the-templater-stopped-before-it-352a06ff = templater zatrzymał się przed zakończeniem

template-editor-the-templater-stopped-before-it-c41eae36 = Templater zatrzymał się przed zakończeniem.
