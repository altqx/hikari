template-editor-template-editor = Edytor szablonów

# A time a template took: %1 milliseconds
template-editor-ms = { $arg1 } ms

# A time a template took: %1 seconds
template-editor-s = { $arg1 } s

template-editor-preview-on-the-video = Podgląd na wideo

template-editor-the-karaoke-templater-runs-on = Działa na otwartym pliku napisów po wczytaniu wbudowanego templatera karaoke.

template-editor-new = Nowy

template-editor-delete = Usuń szablon

template-editor-line-baa1bbac = Linijka { $arg1 }, { $arg2 }

template-editor-apply-templates = Zastosuj szablony

template-editor-in-this-file-1-template = W tym pliku 1 szablon uruchamia kod Lua.

# Details of the Lua trust bar over the Template editor: "In this file, 3 templates run Lua code."
template-editor-in-this-file-templates-run = W tym pliku szablony ({ $arg1 }) uruchamiają kod Lua.

# While the templates are applied: %1 how far the run is, in percent
template-editor-applying-templates-bdfe0949 = Stosowanie szablonów · { $arg1 }%

template-editor-applying-templates-cd254d64 = Stosowanie szablonów…

template-editor-stop = Zatrzymaj

template-editor-show-the-line = Pokaż linijkę

template-editor-details = Szczegóły

template-editor-no-templates-in-this-file = Brak szablonów w tym pliku

template-editor-new-template = Nowy szablon

template-editor-from-a-preset-5e9ce4ba = Z presetu…

template-editor-templates-turn-karaoke-lines-into = Szablony generują linijki efektów z linijek karaoke po ich zastosowaniu.

template-editor-templates-make-effect-lines-live = Szablony generują linijki efektów z linijek karaoke i aktualizują się automatycznie.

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

template-editor-no-templates-yet-add-one = Brak szablonów. Dodaj szablon przyciskiem Nowy, aby zobaczyć go tutaj w podglądzie.

template-editor-these-templates-made-the-active = Ta linijka została wygenerowana bez źródłowej linijki karaoke. Zastosuj szablony do całego pliku, aby zobaczyć podgląd.

# The preview's column: the Line's layer
template-editor-l = W

template-editor-start = Początek

template-editor-end = Koniec

template-editor-text-4c8f9839 = Tekst

template-editor-apply-is-off-while-a = Popraw błędy szablonów przed zastosowaniem.

# After an Apply with problems: %n the Lines written, %1 the karaoke Lines they came from ("1 karaoke line", "%n karaoke lines")
template-editor-applied-with-problems-lines-from =
    { $count ->
        [one] Zastosowano z problemami: { $count } linijka (źródło: { $arg1 }, zobacz dziennik). Cofnij usuwa ją jednym krokiem.
        [few] Zastosowano z problemami: { $count } linijki (źródło: { $arg1 }, zobacz dziennik). Cofnij usuwa je jednym krokiem.
       *[other] Zastosowano z problemami: { $count } linijek (źródło: { $arg1 }, zobacz dziennik). Cofnij usuwa je jednym krokiem.
    }

# After Apply: %n the Lines written, %1 the karaoke Lines they came from ("1 karaoke line", "%n karaoke lines"), %2 the run's time
template-editor-applied-lines-from-in-s =
    { $count ->
        [one] Zastosowano: { $count } linijka (źródło: { $arg1 }) w { $arg2 } s. Cofnij usuwa ją jednym krokiem.
        [few] Zastosowano: { $count } linijki (źródło: { $arg1 }) w { $arg2 } s. Cofnij usuwa je jednym krokiem.
       *[other] Zastosowano: { $count } linijek (źródło: { $arg1 }) w { $arg2 } s. Cofnij usuwa je jednym krokiem.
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

template-editor-no-preview-of-line-the = Nie można wyświetlić podglądu linijki { $arg1 }: szablon zakończył się błędem.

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

template-editor-uses-karaok-template-syntax-switch = Używa składni szablonów karaOK. Zmień język szablonów na karaOK, aby go użyć.

template-editor-nothing-runs-until-you-trust = Kod Lua nie uruchomi się, dopóki nie zaufasz temu plikowi. Wybierz Podgląd na pasku powyżej.

template-editor-the-new-line-goes-above = Wstawiany nad pierwszą linijką karaoke z jej stylem.

template-editor-the-new-template-goes-last = Dodawany po istniejących szablonach ze stylem pierwszej linijki karaoke.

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

template-editor-the-effect-text-keeps-the = Zapisuje standardową składnię szablonu w polu efektu.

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
template-editor-preview-line = Podgląd · linijka { $arg1 } · { $arg2 }

template-editor-last-run-that-worked = ostatnie udane uruchomienie

template-editor-not-applied = nie zastosowano

template-editor-classic-fill = Klasyczne wypełnienie

template-editor-staggered-fade = Kaskadowe pojawianie

template-editor-syllables-fade-in-one-after = Sylaby pojawiają się kolejno, podświetlają podczas śpiewania i znikają razem.

template-editor-colour-sweep = Przejście koloru

template-editor-a-second-colour-wipes-across = Drugi kolor przesuwa się od lewej do prawej po każdej sylabie podczas śpiewania.

template-editor-scale-pop = Powiększenie

template-editor-each-syllable-swells-as-it = Każda sylaba powiększa się podczas śpiewania, a potem wraca do zwykłego rozmiaru w kolorze zaśpiewanym.

template-editor-bounce = Podskok

template-editor-each-syllable-hops-up-and = Każda sylaba podskakuje i opada podczas śpiewania.

template-editor-glow = Poświata

template-editor-a-soft-halo-flares-behind = Miękka poświata rozbłyska za każdą sylabą podczas śpiewania, a potem gaśnie.

template-editor-sparkles = Iskierki

template-editor-small-sparks-scatter-from-each = Drobne iskierki rozsypują się z każdej sylaby podczas śpiewania.

template-editor-echo = Echo

template-editor-a-copy-of-each-syllable = Kopia każdej sylaby powiększa się i zanika podczas śpiewania.

template-editor-falling-letters = Spadające litery

template-editor-letters-drop-into-place-one = Litery opadają na miejsce jedna po drugiej, a potem rozświetlają się sylaba po sylabie.

template-editor-colour-per-line = Kolor na linijkę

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

template-editor-index-of-the-line-in = indeks linijki w pliku, łącznie z poprzedzającymi wpisami Script Info i stylów

template-editor-x-of-the-line-s-f443a2eb = x lewej krawędzi linijki (px)

template-editor-x-of-the-line-s-f59bd641 = x środka linijki (px)

template-editor-x-of-the-line-s-007b8aff = x prawej krawędzi linijki (px)

template-editor-width-of-the-line-px = szerokość linijki (px)

template-editor-y-of-the-line-s-0ad5f982 = y górnej krawędzi linijki (px)

template-editor-y-of-the-line-s-efa9ac1c = y środka linijki (px)

template-editor-y-of-the-line-s-3fc78a24 = y dolnej krawędzi linijki (px)

template-editor-height-of-the-line-px = wysokość linijki (px)

template-editor-skdur-the-line-s-duration = skdur; czas trwania linijki w centysekundach w szablonie pre-line

template-editor-smid-from-the-line-s = smid, od początku linijki; lmid, od początku wideo, w szablonie pre-line (ms)

template-editor-sets-the-generated-line-s-d90394db = ustawia czas wygenerowanej linijki, zależnie od trybu

template-editor-sets-the-generated-line-s-86620c25 = ustawia warstwę wygenerowanej linijki

template-editor-sets-the-generated-line-s-601924ce = ustawia styl wygenerowanej linijki

template-editor-the-line-being-generated = generowana linijka

template-editor-the-karaoke-line = linijka karaoke

template-editor-lines-take-turns-through-a = Linijki przechodzą kolejno przez paletę kolorów wypełnienia.

template-editor-the-karaoke-fills-from-left = Wypełnia się od lewej do prawej, pojawiając się z linijką i znikając po niej.

template-editor-word-pop = Powiększenie słów

template-editor-each-word-swells-as-it = Każde słowo powiększa się na początku i wraca do normy podczas śpiewania.

template-editor-word-wipe = Przejście po słowach

template-editor-the-line-shows-whole-and = Pokazuje całą linijkę, a drugi kolor przesuwa się po każdym słowie podczas śpiewania.

template-editor-letter-cascade = Kaskada liter

template-editor-letters-appear-one-after-another = Litery pojawiają się jedna po drugiej wzdłuż linijki przed jej zaśpiewaniem.

template-editor-letter-shimmer = Migotanie liter

template-editor-each-letter-tilts-and-brightens = Każda litera pochyla się i rozjaśnia podczas śpiewania, a potem prostuje.

template-editor-furigana-rise = Unoszenie furigany

template-editor-furigana-rises-into-place-over = Furigana unosi się na miejsce nad każdą sylabą podczas śpiewania.

template-editor-early-lead-in = Wczesne podświetlenie

template-editor-each-syllable-lights-up-a = Każda sylaba rozświetla się chwilę przed zaśpiewaniem.

template-editor-wave-bounce = Falowanie

template-editor-each-syllable-bobs-up-and = Każda sylaba unosi się i opada po fali sinusoidalnej podczas śpiewania (ln.kara).

template-editor-shape-burst = Rozbłysk kształtów

template-editor-six-stars-burst-out-of = Sześć gwiazdek rozprasza się z każdej sylaby podczas śpiewania (ln.kara).

template-editor-line-gradient = Gradient linijki

template-editor-the-line-s-letters-run = Litery linijki przechodzą przez pasmo kolorów od lewej do prawej (ln.kara).

template-editor-thai-fade = Tajskie pojawianie

template-editor-each-character-cluster-fades-in = Każdy klaster znaków pojawia się podczas śpiewania, dzięki czemu tajskie samogłoski i znaki tonów zostają na swoich literach.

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

template-editor-sstart-lstart-in-a-pre = sstart; lstart w szablonie pre-line

template-editor-send-lend-in-a-pre = send; lend w szablonie pre-line

template-editor-sdur-ldur-in-a-pre = sdur; ldur w szablonie pre-line (ms)

template-editor-si-li-in-a-pre = si; li w szablonie pre-line

template-editor-sleft-lleft-in-a-pre = sleft; lleft w szablonie pre-line

template-editor-scenter-lcenter-in-a-pre = scenter; lcenter w szablonie pre-line

template-editor-sright-lright-in-a-pre = sright; lright w szablonie pre-line

template-editor-swidth-lwidth-in-a-pre = swidth; lwidth w szablonie pre-line

template-editor-stop-ltop-in-a-pre = stop; ltop w szablonie pre-line

template-editor-smiddle-lmiddle-in-a-pre = smiddle; lmiddle w szablonie pre-line

template-editor-sbottom-lbottom-in-a-pre = sbottom; lbottom w szablonie pre-line

template-editor-sheight-lheight-in-a-pre = sheight; lheight w szablonie pre-line

template-editor-sx-lx-in-a-pre = sx; lx w szablonie pre-line

template-editor-sy-ly-in-a-pre = sy; ly w szablonie pre-line

template-editor-runs-the-template-this-many = uruchamia szablon podaną liczbę razy

template-editor-sets-the-loop-s-counter = ustawia licznik i liczbę powtórzeń pętli

template-editor-keeps-a-value-for-recall = zapisuje wartość dla recall i ją zwraca

template-editor-keeps-a-value-when-the = zachowuje wartość, gdy warunek jest spełniony

template-editor-a-value-kept-by-remember = wartość zapamiętana przez remember

template-editor-the-loop-s-counter-from = licznik pętli, od 1

template-editor-the-loop-s-count = liczba powtórzeń pętli

template-editor-the-syllable = sylaba

template-editor-the-syllable-a-furigana-part = sylaba, na której jest część furigany

template-editor-the-script-s-resolution-and = rozdzielczość i właściwości skryptu

template-editor-lua-s-math-library = biblioteka math języka Lua

template-editor-lua-s-string-library = biblioteka string języka Lua

template-editor-every-global-karaskel-s-included = wszystkie zmienne globalne, w tym karaskel

template-editor-line-45925605 = { $arg1 }, wiersz { $arg2 }: { $arg3 }

# Where a template stopped: %1 the template's Effect, %2 Lua's message
template-editor-text-ead9191f = { $arg1 }: { $arg2 }

template-editor-templates-applied-with-problems-and =
    { $count ->
        [one] Zastosowano szablony z problemami: { $arg1 } (i jeszcze { $count }).
        [few] Zastosowano szablony z problemami: { $arg1 } (i jeszcze { $count }).
       *[other] Zastosowano szablony z problemami: { $arg1 } (i jeszcze { $count }).
    }

template-editor-templates-applied-with-problems = Zastosowano szablony z problemami: { $arg1 }.

template-editor-templates-not-applied = Nie zastosowano szablonów: { $arg1 }.

template-editor-the-templater-stopped-before-it-352a06ff = templater zatrzymał się przedwcześnie

# A plugin's karaoke preset in the Template editor: the preset's title, then the plugin's name.
template-editor-text-ff6a670c = { $arg1 } ({ $arg2 })

template-editor-the-templater-stopped-before-it-c41eae36 = Templater zatrzymał się przedwcześnie.

template-editor-template-language = Język szablonów

template-editor-binds-ln-kara-to-the = wiąże ln.kara ze środowiskiem szablonu i dodaje jego skróty

template-editor-the-unit-s-start-plus = początek jednostki plus ułamek jej czasu trwania (ms)

template-editor-this-share-of-the-unit = ułamek czasu trwania jednostki lub pełny czas przy pominięciu (ms)

template-editor-sets-a-template-variable-to = jednorazowo ustawia zmienną szablonu na losową liczbę całkowitą

template-editor-tags-and-sizes-of-the-939b118b = tagi i rozmiary linijki karaoke

template-editor-tags-and-sizes-of-the-509d0ab0 = tagi i rozmiary bieżącej jednostki

template-editor-builds-pos-move-and-t = buduje tagi \pos, \move i \t

template-editor-periodic-animation-as-t-steps = okresowa animacja jako kroki \t

template-editor-colours-from-rgb-or-hsl = kolory z RGB lub HSL

template-editor-rounding-ranges-and-interpolation = zaokrąglanie, zakresy i interpolacja

template-editor-drawings-for-p1 = rysunki dla \p1

template-editor-the-progress-bar = pasek postępu

template-editor-the-first-of-each-named-c6c9ee3b = pierwszy z każdego nazwanego tagu w linijce karaoke

template-editor-every-one-of-each-named-695d9445 = każdy z nazwanych tagów w linijce karaoke

template-editor-the-karaoke-line-s-colour = kolor N linijki karaoke lub jej stylu

template-editor-the-karaoke-line-s-alpha = alfa N linijki karaoke lub jej stylu

template-editor-the-style-s-colour-n = kolor N stylu

template-editor-the-style-s-alpha-n = alfa N stylu

template-editor-lead-in-and-lead-out = wejście i wyjście, z \fad lub pustych skrajnych sylab (ms)

template-editor-characters-in-the-karaoke-line-acae9030 = znaki w linijce karaoke bez tagów

template-editor-characters-in-the-karaoke-line-730714aa = znaki w tekście linijki karaoke

template-editor-characters-in-the-karaoke-line-c3f827cb = znaki w linijce karaoke w oryginalnej postaci

template-editor-the-first-of-each-named-f8218a89 = pierwszy z każdego nazwanego tagu w jednostce

template-editor-every-one-of-each-named-cc2e791b = każdy z nazwanych tagów w jednostce

template-editor-the-unit-s-colour-n = kolor N jednostki lub jej stylu

template-editor-the-unit-s-alpha-n = alfa N jednostki lub jej stylu

template-editor-characters-in-the-unit-without = znaki w jednostce bez tagów

template-editor-characters-in-the-unit-s = znaki w tekście jednostki

template-editor-an-and-pos-at-the = \an i \pos w punkcie zakotwiczenia jednostki

template-editor-an-and-move-from-offsets = \an i \move z przesunięć do punktu zakotwiczenia jednostki

template-editor-vertical-placement-for-kanji-in = pionowe rozmieszczenie znaków kanji w trybie karaOK

template-editor-t-with-whole-millisecond-times = \t z czasami w pełnych milisekundach

template-editor-reads-a-t-into-a = wczytuje \t do tabeli

template-editor-changes-a-t-s-times = zmienia czasy lub tagi w \t

template-editor-reads-a-move-into-a = wczytuje \move do tabeli

template-editor-a-wave-sine-square-triangle = fala: sinus, prostokąt, trójkąt, piła lub szum

template-editor-t-steps-that-follow-a = kroki \t podążające za falą

template-editor-a-colour-from-red-green = kolor z RGB (0–255)

template-editor-a-colour-from-hue-saturation-4d6a7e23 = kolor z HSL (0–255)

template-editor-a-colour-from-hue-saturation-35e601dd = kolor z barwy, nasycenia i luminancji (0–255)

template-editor-reads-or-adds-to-a-b573b3bd = odczytuje lub przesuwa kanały RGB koloru

template-editor-reads-or-adds-to-a-9d4bc40f = odczytuje lub przesuwa kanały HSL koloru

template-editor-n-kept-between-min-and = ogranicza n między min a max

template-editor-n-wrapped-into-a-range = zawija n do zakresu

template-editor-n-bounced-back-and-forth = odbija n tam i z powrotem w zakresie

template-editor-the-logarithm-of-n-to = logarytm z n przy podanej podstawie

template-editor-1-for-a-negative-n = -1 dla ujemnego n, inaczej 1

template-editor-n-rounded-to-this-many = zaokrągla n do podanej liczby miejsc po przecinku

template-editor-n-rounded-to-a-whole = zaokrągla n do najbliższej liczby całkowitej

template-editor-a-random-number-to-4 = liczba losowa do 4 miejsc po przecinku

template-editor-between-two-numbers-colours-or = interpoluje między dwiema liczbami, kolorami lub wartościami alfa

template-editor-between-two-values-with-acceleration = interpoluje między dwiema wartościami z przyspieszeniem

template-editor-a-drawing-moved-by-x = rysunek przesunięty o x i y

template-editor-a-rectangle-drawing = rysunek prostokąta

template-editor-a-rectangle-drawing-with-round = rysunek prostokąta z zaokrąglonymi rogami

template-editor-a-circle-drawing = rysunek okręgu

template-editor-an-equilateral-triangle-drawing = rysunek trójkąta równobocznego

template-editor-a-regular-polygon-drawing = rysunek wielokąta foremnego

template-editor-a-gear-drawing = rysunek koła zębatego

template-editor-a-ready-made-drawing = gotowy rysunek

template-editor-sets-the-progress-bar-0 = ustawia pasek postępu (0–1)

template-editor-sets-a-template-variable = ustawia zmienną szablonu

template-editor-n-rounded-down = zaokrągla n w dół

template-editor-karaok-s-ln-kara-library = biblioteka ln.kara z karaOK
