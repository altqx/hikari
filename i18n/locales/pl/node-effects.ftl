node-effects-opens-node-effects-with-the = Otwiera efekty węzłów z zaznaczonymi linijkami jako źródłami dla grafu typesettingu

node-effects-edits-this-file-s-node = Edytuje efekty węzłów tego pliku na płótnie, z podglądem na wideo

node-effects-bypassed-passes-nothing-through = „{ $arg1 }” pominięty: nic nie przekazuje dalej

node-effects-bypassed-passes-through = „{ $arg1 }” pominięty: przekazuje dalej { $arg2 }

node-effects-node-effects = Efekty węzłów

node-effects-minimap = Minimapa

node-effects-graph-8163805a = Graf

node-effects-graph-6df83d14 = Graf: { $arg1 }

node-effects-node = Węzeł

node-effects-source-lines = Linijki źródłowe

node-effects-undo = Cofnij

node-effects-select-the-lines-a-typesetting = Zaznacz linijki, na których uruchomić graf typesettingu.

# A node on the canvas for a screen reader: "Choose, palette: 1 of 1 inputs wired"
node-effects-of-inputs-wired = { $arg1 }, { $arg2 }: podłączono { $arg3 } z { $arg4 } wejść

node-effects-that-node-doesn-t-fit = Tego węzła nie można wstawić w to połączenie.

node-effects-add-node-cfb3ebda = Dodaj węzeł

# The graph's size in the Graph header: "12 nodes · 13 wires"
node-effects-1-node = 1 węzeł

# The node menu's heading when it acts on several nodes: "3 nodes"
node-effects-nodes-c6df613e =
    { $count ->
        [one] { $count } węzeł
        [few] { $count } węzły
       *[other] { $count } węzłów
    }

node-effects-1-wire = 1 połączenie

node-effects-wires =
    { $count ->
        [one] { $count } połączenie
        [few] { $count } połączenia
       *[other] { $count } połączeń
    }

node-effects-fit-the-graph-in-view = Dopasuj graf do widoku

# The canvas zoom: "100 %"
node-effects-text-b4cc66b3 = { $arg1 } %

# The title a new frame on the node graph gets
node-effects-frame = Ramka

node-effects-bypassed = Pominięty

node-effects-zoom-out = Pomniejsz

node-effects-reset-to-100 = Przywróć 100 %

node-effects-zoom-in = Powiększ

# Details of the Lua trust bar: the id of the graph's Lua node, e.g. "In this graph, Lua code runs in the node “sweep”."
node-effects-in-this-graph-lua-code-8ac53922 = W tym grafie kod Lua działa w węźle „{ $arg1 }”.

# Details of the Lua trust bar: the ids of the graph's Lua nodes, joined by ”, “ as in "the nodes “sweep”, “glow”."
node-effects-in-this-graph-lua-code-c723fa3c = W tym grafie kod Lua działa w węzłach „{ $arg1 }”.

node-effects-applying-node-effect = Stosowanie efektu węzłów…

# While Apply runs: %1 the Lines done so far, %n all the Lines it runs on
node-effects-applying-node-effect-of-line =
    { $count ->
        [one] Stosowanie efektu węzłów · { $arg1 } z { $count } linijki
        [few] Stosowanie efektu węzłów · { $arg1 } z { $count } linijek
       *[other] Stosowanie efektu węzłów · { $arg1 } z { $count } linijek
    }

# While Apply runs: %1 the karaoke Lines done so far, %n all the karaoke Lines it runs on
node-effects-applying-node-effect-of-karaoke =
    { $count ->
        [one] Stosowanie efektu węzłów · { $arg1 } z { $count } linijki karaoke
        [few] Stosowanie efektu węzłów · { $arg1 } z { $count } linijek karaoke
       *[other] Stosowanie efektu węzłów · { $arg1 } z { $count } linijek karaoke
    }

node-effects-stop = Zatrzymaj

node-effects-has-a-problem = Ma problem

node-effects-node-name = Nazwa węzła

node-effects-not-trusted = Niezaufany

node-effects-1-more-output = Jeszcze 1 wyjście

node-effects-more-outputs =
    { $count ->
        [one] Jeszcze { $count } wyjście
        [few] Jeszcze { $count } wyjścia
       *[other] Jeszcze { $count } wyjść
    }

node-effects-fewer-outputs = Mniej wyjść

node-effects-insert-a-node-here-d7b7673c = Wstaw tu węzeł

node-effects-this-file-has-no-node = Ten plik nie ma jeszcze efektów węzłów

node-effects-this-graph-can-t-be = Nie można odczytać tego grafu

node-effects-a-graph-turns-karaoke-lines = Graf generuje nowe linijki z linijek karaoke. Jest zapisywany jako linijka komentarza, a wygenerowane linijki są oznaczane jako „fx” z jego nazwą.

node-effects-a-graph-in-a-hss = Graf generuje nowe linijki z linijek karaoke i zapisuje się jako osobny blok. Twoje linijki karaoke pozostają nietknięte, a wygenerowane linijki aktualizują się automatycznie podczas edycji.

node-effects-new-graph = Nowy graf

node-effects-from-a-preset = Z presetu

node-effects-from-the-library = Z biblioteki

node-effects-number = Liczba

node-effects-text-a933a209 = Tekst

node-effects-colour = Kolor

node-effects-alpha-47ae0306 = Alfa

node-effects-time-64d916b3 = Czas

node-effects-point = Punkt

node-effects-tags = Tagi

node-effects-drawing = Rysunek

node-effects-yes-or-no = Tak lub nie

node-effects-units = Jednostki

node-effects-texture = Tekstura

# Under the levels field of Texture levels: how many levels it makes and how large each generated Line's drawing is
node-effects-texture-size =
    { $count ->
        [one] { $count } poziom · { $kilobytes } KB na linijkę
        [few] { $count } poziomy · { $kilobytes } KB na linijkę
       *[other] { $count } poziomów · { $kilobytes } KB na linijkę
    }

# Over the Add node list after a wire is dropped in empty space: "Nodes with a Tags input, for fade › tags"
node-effects-nodes-with-a-input-for = Węzły z wejściem { $arg1 }, dla { $arg2 } › { $arg3 }

node-effects-recently-added = Ostatnio dodane

node-effects-all = Wszystkie

node-effects-maths = Matematyka

node-effects-snippets-3f1ec35a = Snippety

node-effects-plugins = Wtyczki

node-effects-this-project = Ten projekt

node-effects-yours = Twoje

node-effects-snippets-cae914be = Snippety · { $arg1 }

# Over the Add node list when inserting into a wire: "Nodes that fit sweep › colour → pop › colour"
node-effects-nodes-that-fit = Węzły pasujące do { $arg1 } › { $arg2 } → { $arg3 } › { $arg4 }

# After a snippet's name in the Add node list, under a heading that already names its library
node-effects-snippet-108a97f0 = snippet

# After a snippet's name in the Add node list: "Yours · snippet"
node-effects-snippet-7f2dbff2 = { $arg1 } · snippet

# After a plugin node's name in the Add node list: "Tags · plugin Sparkle"
node-effects-plugin = { $arg1 } · wtyczka { $arg2 }

# After a node found only by its description in the Add node list: "Units · in its description"
node-effects-in-its-description = { $arg1 } · w opisie

node-effects-search-nodes-that-fit = Szukaj pasujących węzłów

node-effects-search-nodes-snippets-and-plugins = Szukaj węzłów, snippetów i wtyczek

node-effects-wired-from = Połączony z { $arg1 } › { $arg2 }

node-effects-inserts-between-and = Wstawia między { $arg1 } › { $arg2 } a { $arg3 } › { $arg4 }

node-effects-result-s-tab-next-category =
    { $count ->
        [one] { $count } wynik · Tab: następna kategoria
        [few] { $count } wyniki · Tab: następna kategoria
       *[other] { $count } wyników · Tab: następna kategoria
    }

node-effects-adds-at-the-pointer = Dodaje pod wskaźnikiem

node-effects-adds-at-the-centre = Dodaje na środku

node-effects-nodes-2843924b = Węzły

node-effects-no-node-matches = Brak pasujących węzłów.

node-effects-no-node-fits-this-wire = Żaden węzeł nie pasuje do tego połączenia.

node-effects-move = przejdź

node-effects-add = dodaj

node-effects-add-and-keep-open = dodaj i nie zamykaj

node-effects-close-1793b949 = zamknij

# A time a node effect took: %1 milliseconds
# ----------
# The preview's Lines and the run's time: "6 lines · 3.8 ms"
node-effects-ms-128e54c8 = { $arg1 } ms

node-effects-not-wired = Niepodłączone

node-effects-disconnect = Rozłącz

node-effects-choose-a-colour = Wybierz kolor

node-effects-select-a-node-to-see = Wybierz węzeł, aby zobaczyć jego pola.

node-effects-nodes-927e4992 =
    { $count ->
        [one] { $count } węzeł typu { $arg1 }
        [few] { $count } węzły typu { $arg1 }
       *[other] { $count } węzłów typu { $arg1 }
    }

node-effects-is-not-a-node-this = HikariSub nie rozpoznaje węzła „{ $arg1 }”. Może pochodzić z nowszej wersji. Zaktualizuj HikariSub lub usuń węzeł; jego pola i połączenia pozostaną zachowane do tego czasu.

node-effects-drag-a-value-to-change = Przeciągnij wartość, aby ją zmienić · Shift daje małe kroki

node-effects-wired = Podłączone

# The Node panel's heading for the values from the last preview run on a line
node-effects-on-line = Na linijce { $arg1 }

node-effects-from-the-last-run-a = z ostatniego uruchomienia · { $arg1 } na linijkę

# An output's wires in the Node panel: "→ fade › tags, emit › tags"
node-effects-text-8288c105 = → { $arg1 }

node-effects-selection = Zaznaczenie

# A node's port in a heading: "pop › scale"
node-effects-text-0a130562 = { $arg1 } › { $arg2 }

node-effects-copy-a99274c1 = Kopiuj

node-effects-cut = Wytnij

node-effects-disconnect-all = Rozłącz wszystko

node-effects-bypass = Pomiń

node-effects-collapse = Zwiń

node-effects-group = Grupuj

node-effects-put-in-a-frame = Umieść w ramce

# Opens the user guide at the node's page: About “Transform”
node-effects-about = O węźle „{ $arg1 }”

node-effects-delete = Usuń

node-effects-add-node-3cc62b1b = Dodaj węzeł…

node-effects-paste = Wklej

node-effects-select-all = Zaznacz wszystko

node-effects-add-a-frame = Dodaj ramkę

node-effects-fit-the-graph = Dopasuj graf

node-effects-zoom-to-100 = Powiększenie 100 %

# A wire's menu heading: "sweep › colour → pop › colour"
node-effects-text-6294ebef = { $arg1 } → { $arg2 }

node-effects-insert-a-node-here-7c43d2c9 = Wstaw tu węzeł…

node-effects-add-a-reroute-point = Dodaj punkt przekierowania

# A port's menu heading: "pop › scale · Number"
node-effects-text-185ea33c = { $arg1 } · { $arg2 }

node-effects-connect-to = Połącz z…

node-effects-connect-from = Połącz od…

# Sets an input's field back to its default: "Reset to 100"
node-effects-reset-to = Przywróć { $arg1 }

# A check row in an input's menu: edit the input's value on the node's card
node-effects-show-on-the-node = Pokaż na węźle

node-effects-search-inputs = Szukaj wejść

node-effects-search-outputs = Szukaj wyjść

node-effects-no-input-can-take-this = Brak zgodnego wejścia dla tego wyjścia.

node-effects-no-output-can-feed-this = Brak zgodnego wyjścia dla tego wejścia.

# Removes the frame but keeps the nodes in it
node-effects-delete-the-frame = Usuń ramkę

node-effects-values-from-the-last-run = Wybierz pojedynczy węzeł, aby sprawdzić wartości z ostatniego uruchomienia.

node-effects-problems-266ce18e = Problemy

node-effects-name = Nazwa

node-effects-fields = Pola

node-effects-mixed = Różne

# Read out by screen readers for a Node panel field whose value isn't the node's default
node-effects-changed-from-the-default = Zmieniono względem wartości domyślnej

node-effects-reset-to-the-default = Przywróć domyślne

# Under a Random node's seed: its numbers also depend on the graph's seed
node-effects-graph-seed = + ziarno grafu { $arg1 }

# Selects and centres the node a wired input comes from
node-effects-go-to = Przejdź do „{ $arg1 }”

node-effects-default = Domyślne

# The axis after a point's coordinate in the Node panel
node-effects-x = x

node-effects-y = y

node-effects-pick-on-the-video = Wskaż na wideo

node-effects-alpha-103424a1 = Alfa { $arg1 }

node-effects-time-a3f45c76 = Czas { $arg1 }

node-effects-lua-code = Kod Lua

node-effects-value-77936790 = Wartość { $arg1 }

node-effects-remove-value = Usuń wartość { $arg1 }

node-effects-add-value = Dodaj wartość

# A field's range in the Node panel, and the refusal of a smaller value: "At least 1"
node-effects-at-least = Co najmniej { $arg1 }

# A field's range in the Node panel, and the refusal of a larger value: "At most 400"
node-effects-at-most = Najwyżej { $arg1 }

# A refused value in the Node panel: "Between 10 and 400"
node-effects-between-and = Od { $arg1 } do { $arg2 }

# A unit after a number in the Node panel: pixels
node-effects-px = px

# A unit after a karaoke time in the Node panel: centiseconds
node-effects-cs = cs

# The unit after a time in the Node panel: milliseconds
node-effects-ms-22ac97cf = ms

# Placeholder in Move's optional Lua path expression field
node-effects-lua-e-g-u-x = Lua, np. u.x + t * 80, u.y

node-effects-enter-a-number = Wpisz liczbę

node-effects-enter-a-whole-number = Wpisz liczbę całkowitą

node-effects-enter-alpha-values-0-255 = Wpisz wartości alfa 0–255 i czasy w ms

node-effects-enter-x-and-y-as = Wpisz X i Y jako liczby

node-effects-enter-a-colour-as-rrggbb = Wpisz kolor jako #RRGGBB

# A refused path list in the Node panel's Move node
node-effects-enter-at-least-two-points = Wpisz co najmniej dwa punkty jako x1, y1, x2, y2…

# Approximate smoothing window in video frames beside Audio peaks' Smoothing field: "≈ 2 frames"
node-effects-frame-s =
    { $count ->
        [one] ≈ { $count } klatka
        [few] ≈ { $count } klatki
       *[other] ≈ { $count } klatek
    }

node-effects-enter-a-name = Wpisz nazwę

node-effects-use-only-letters-digits-and = Używaj tylko liter, cyfr, _ i -

# A refused node name: “fade” is the name another node has
node-effects-another-node-is-called = Inny węzeł ma już nazwę „{ $arg1 }”.

node-effects-new-seed = Nowe ziarno

node-effects-x-position = Pozycja X

node-effects-y-position = Pozycja Y

node-effects-outputs = Wyjścia

node-effects-not-run-the-graph-has = Nie uruchomiono: graf ma problemy.

node-effects-not-run-the-file-s = Nie uruchomiono: kod Lua tego pliku nie jest zaufany.

node-effects-no-values-this-node-didn = Brak wartości: ten węzeł nie uruchomił się na tej linijce.

# A node's timing beside "On line 46": "from the last run · 0.3 ms a line"; an Emit says how many lines it wrote
node-effects-wrote-lines-in-on-the =
    { $count ->
        [one] Zapisano { $count } linijkę w { $arg1 } w ostatnim uruchomieniu
        [few] Zapisano { $count } linijki w { $arg1 } w ostatnim uruchomieniu
       *[other] Zapisano { $count } linijek w { $arg1 } w ostatnim uruchomieniu
    }

node-effects-1-line = 1 linijka

node-effects-lines =
    { $count ->
        [one] { $count } linijka
        [few] { $count } linijki
       *[other] { $count } linijek
    }

node-effects-preview-on-the-video = Podgląd na wideo

node-effects-loop-the-line = Zapętl linijkę

node-effects-preview = Podgląd

node-effects-preview-on-line = Podgląd na linijce { $arg1 }

# Writes the PlayRes the preview uses into a file that has none; %1×%2 is the size
node-effects-set-to = Ustaw { $arg1 }×{ $arg2 }

node-effects-kept-from-the-last-run = Zachowano z ostatniego udanego uruchomienia

node-effects-no-lines-to-preview-on = Brak linijek do podglądu. Zaznacz linijki na liście napisów, a następnie wybierz Napisy › Graf typesettingu…, aby rozpocząć.

node-effects-no-karaoke-line-of-this = Brak linijek karaoke w stylu tego grafu do podglądu.

node-effects-nothing-runs-until-you-trust = Nic nie zostanie uruchomione, dopóki nie zaufasz kodowi Lua tego pliku. Wybierz Podgląd powyżej, aby zezwolić.

node-effects-no-preview-the-graph-has = Brak podglądu: graf ma problemy.

node-effects-the-graph-writes-no-lines = Ten graf nie tworzy żadnych linijek dla linijki { $arg1 }.

# Which karaoke lines the graph applies to: "24 karaoke lines, Default" or "24 karaoke lines, all styles"
node-effects-1-karaoke-line = 1 linijka karaoke

node-effects-karaoke-lines =
    { $count ->
        [one] { $count } linijka karaoke
        [few] { $count } linijki karaoke
       *[other] { $count } linijek karaoke
    }

node-effects-all-styles-3d46a9d8 = wszystkie style

node-effects-chosen-line-s =
    { $count ->
        [one] { $count } wybrana linijka
        [few] { $count } wybrane linijki
       *[other] { $count } wybranych linijek
    }

# References the file keeps to chosen Lines that match no Line any more
node-effects-chosen-line-s-weren-t =
    { $count ->
        [one] Nie znaleziono { $count } wybranej linijki
        [few] Nie znaleziono { $count } wybranych linijek
       *[other] Nie znaleziono { $count } wybranych linijek
    }

# Chosen Lines that a gradient, layers, frames or motion of the .hss already makes Lines from
node-effects-chosen-lines-with-an-effect =
    { $count ->
        [one] { $count } wybrana linijka ma już efekt lub ruch i zostanie pominięta
        [few] { $count } wybrane linijki mają już efekt lub ruch i zostaną pominięte
       *[other] { $count } wybranych linijek ma już efekt lub ruch i zostanie pominiętych
    }

node-effects-text-actor-or-time = Tekst, aktor lub czas

node-effects-chosen = Wybrane

node-effects-show = Pokaż

# Ticks every Line of the Style the list shows, such as "Choose all Sign"
node-effects-choose-all-766aaa84 = Wybierz wszystkie

node-effects-choose-all-8a2a5b8c = Wybierz wszystkie { $arg1 }

node-effects-clear = Wyczyść

node-effects-use-the-grid-s-selection = Użyj zaznaczenia z listy napisów

node-effects-1-selected-line = 1 zaznaczona linijka

node-effects-selected-lines =
    { $count ->
        [one] { $count } zaznaczona linijka
        [few] { $count } zaznaczone linijki
       *[other] { $count } zaznaczonych linijek
    }

node-effects-line-e77fc286 = Linijka { $arg1 }, { $arg2 }

node-effects-line-1024d166 = Linijka { $arg1 }

node-effects-pick-or-add-a-graph = Wybierz lub utwórz graf, aby zobaczyć jego docelowe linijki karaoke.

node-effects-no-graph = Brak grafu

node-effects-style = Styl

node-effects-all-styles-47cacef4 = Wszystkie style

node-effects-seed = Ziarno

node-effects-no-problems = Brak problemów

node-effects-1-problem = 1 problem

node-effects-problems-0b2e6b50 =
    { $count ->
        [one] { $count } problem
        [few] { $count } problemy
       *[other] { $count } problemów
    }

node-effects-apply-stopped-with-a-problem = Stosowanie zatrzymane z powodu problemu. Nic nie zostało zmienione.

# After Apply: %n the Lines written, %1 the karaoke Lines they came from, %2 the run's time
node-effects-applied-lines-from-in =
    { $count ->
        [one] Zastosowano: { $count } linijka z { $arg1 } w { $arg2 }
        [few] Zastosowano: { $count } linijki z { $arg1 } w { $arg2 }
       *[other] Zastosowano: { $count } linijek z { $arg1 } w { $arg2 }
    }

node-effects-apply = Zastosuj

node-effects-apply-to-every-karaoke-line = Zastosuj do wszystkich linijek karaoke

node-effects-apply-options = Opcje stosowania

node-effects-leave-node-effects = Wyjdź z efektów węzłów

node-effects-this-graph-was-saved-by = Ten graf został zapisany w nowszej wersji HikariSub i otwarto go tylko do odczytu. Zaktualizuj HikariSub, aby go edytować.

node-effects-rename-194fe08b = Zmień nazwę…

node-effects-duplicate = Duplikuj

node-effects-save-to-the-library = Zapisz w bibliotece

node-effects-replace-in-this-project-s = Zastąpić „{ $arg1 }” w bibliotece tego projektu?

node-effects-replace-in-your-library = Zastąpić „{ $arg1 }” w Twojej bibliotece?

node-effects-replace = Zastąp

# Opens Source lines; %n is how many Lines the graph runs on
node-effects-sources-chosen-line-s =
    { $count ->
        [one] Źródła: { $count } wybrana linijka
        [few] Źródła: { $count } wybrane linijki
       *[other] Źródła: { $count } wybranych linijek
    }

node-effects-the-file-changed-while-applying = Plik zmienił się podczas stosowania. Nic nie zostało zapisane.

node-effects-apply-again = Zastosuj ponownie

node-effects-apply-to-the-chosen-lines = Zastosuj do wybranych linijek

node-effects-dismiss = Zamknij

node-effects-keeps-a-copy-of-this = Zapisuje kopię w folderze użytkownika, aby używać jej w innych plikach.

node-effects-keeps-a-copy-in-the = Zapisuje kopię w folderze .hikari projektu, aby udostępnić ją wszystkim otwierającym projekt.

node-effects-export-as-template-lines = Eksportuj jako linijki szablonu

node-effects-adds-template-lines-after-the = Dodaje po linijce grafu linijki szablonu karaoke, które odtwarzają ten efekt w Aegisubie.

node-effects-delete-graph = Usuń graf

node-effects-removes-the-graph-line-and = Usuwa linijkę grafu i jego wygenerowane linijki. Możesz to cofnąć.

node-effects-removes-the-graph-and-its-lines = Usuwa graf i jego wygenerowane linijki. Możesz to cofnąć.

node-effects-runs-on-every-karaoke-line = Działa na każdej linijce karaoke w stylu tego grafu, niezależnie od zaznaczenia.

node-effects-apply-to-the-selected-lines = Zastosuj do zaznaczonych linijek

# Heads the node effects' problems list; %n is how many problems the graph has
node-effects-problem-s-apply-waits-until =
    { $count ->
        [one] { $count } problem · Zastosowanie czeka na jego poprawienie
        [few] { $count } problemy · Zastosowanie czeka na ich poprawienie
       *[other] { $count } problemów · Zastosowanie czeka na ich poprawienie
    }

# Heads the node effects' problems list when there are only non-blocking warnings; %n is how many
node-effects-problem-s =
    { $count ->
        [one] { $count } problem
        [few] { $count } problemy
       *[other] { $count } problemów
    }

node-effects-more-options = Więcej opcji

node-effects-only-the-lines-selected-in = Ponownie generuje tylko linijki wybrane w Linijkach źródłowych. Pozostałe zachowują swoje wyniki.

node-effects-select-lines-in-source-lines = Najpierw wybierz linijki w „Linijkach źródłowych”.

node-effects-select-karaoke-lines-in-source = Najpierw wybierz linijki karaoke w „Linijkach źródłowych”.

node-effects-apply-to-the-line-at = Zastosuj do linijki w miejscu odtwarzania

node-effects-these-nodes-have-no-form = Te węzły nie mają odpowiednika w szablonie karaoke, więc grafu nie można wyeksportować:

node-effects-graph-name = Nazwa grafu

node-effects-cancel = Anuluj

node-effects-rename-6e69cb43 = Zmień nazwę

# Tooltip on the video preview badge; %1 is the bound key, such as ""
node-effects-compare-with-the-source-e7ec67de = Porównaj ze źródłem ({ $arg1 })

node-effects-compare-with-the-source-d5cd1eb2 = Porównaj ze źródłem

node-effects-source = Źródło

# Over the video while comparing with the source: %1 is "Source", %2 is the line number
node-effects-line-e6f3ab74 = { $arg1 } · linijka { $arg2 }

# Over the video: the node effects' preview has no source line chosen, or none at the playhead; %1 is "Preview"
node-effects-no-source-line-here = { $arg1 } · brak tu linijki źródłowej

# Over the video: the node effects' preview waits until the file's Lua is trusted; %1 is "Preview"
node-effects-off-until-you-trust-this = { $arg1 } wyłączony, dopóki nie zaufasz temu plikowi

# Over the video: the graph has problems and no earlier run worked; %1 is "Preview"
node-effects-fix-the-problems-to-see = { $arg1 } · popraw problemy, aby go zobaczyć

# Over the video: the file has no PlayRes, and Apply writes this size with the lines; %1 is "Preview", %2×%3 the size
node-effects-no-script-resolution-apply-sets = { $arg1 } · brak rozdzielczości skryptu · Zastosuj ustawi { $arg2 }×{ $arg3 }

# Over the video: %1 is "Preview", then the node effects' preview of Line %2, %3 "not applied" or "last run that worked"
node-effects-line-570a0075 = { $arg1 } · linijka { $arg2 } · { $arg3 }

node-effects-last-run-that-worked = ostatnie udane uruchomienie

node-effects-not-applied = niezastosowane

# In a .hss file, where a graph has no Apply: its lines follow every edit
node-effects-applied-as-you-edit = stosowane na bieżąco

node-effects-yes = tak

node-effects-no = nie

node-effects-value-e1c81c0d = Wartość

node-effects-there-is-no-graph-to = Brak grafu do połączenia.

node-effects-a-can-t-connect-to = { $arg1 } nie może połączyć się z wejściem { $arg2 }.

node-effects-a-node-can-t-take = Węzeł nie może przyjąć własnego wyjścia.

node-effects-that-port-doesn-t-exist = Ten port nie istnieje.

node-effects-that-wire-would-make-a = To połączenie utworzyłoby pętlę.

node-effects-gradient-strips = Paski gradientu

node-effects-each-line-cut-into-eight = Tnie każdą linijkę na osiem pasków w kolorach od różowego do niebieskiego.

node-effects-ring-of-copies = Pierścień kopii

node-effects-eight-copies-of-each-syllable = Umieszcza osiem obróconych kopii każdej sylaby w pierścieniu, gdy jest śpiewana.

node-effects-particle-burst = Wybuch cząsteczek

node-effects-twelve-copies-of-each-syllable = Rozprasza dwanaście znikających kopii każdej sylaby na zewnątrz w losowych kierunkach.

node-effects-audio-pulse = Puls dźwięku

node-effects-each-syllable-grows-with-how = Skaluje każdą sylabę zgodnie z głośnością audio, gdy jest śpiewana. Wymaga otwartego audio.

node-effects-highlight-flashes = Błyski podświetlenia

node-effects-an-outline-flashes-on-each = Błyska obwódką każdej sylaby przy każdym podświetleniu, jak modyfikator multi w templaterze.

node-effects-paint-and-cloud = Farba i chmura

node-effects-syllables-marked-paint-fill-from = Sylaby oznaczone {"{"}\-paint{"}"} wypełniają się od czerwieni do bieli, oznaczone {"{"}\-cloud{"}"} unoszą się i rozmywają, a pozostałe zostają na miejscu.

node-effects-shake = Drżenie

node-effects-one-line-per-frame-step = Tworzy jedną linijkę na krok klatkowy, losowo przesuniętą w wybranej amplitudzie.

node-effects-typewriter = Maszyna do pisania

node-effects-each-character-appears-after-the = Odsłania każdy znak po kolei (według klastra grafemów) aż do końca linijki.

node-effects-fade-by-letter = Zanikanie literami

node-effects-each-character-fades-in-after = Płynnie odsłania każdy znak jeden po drugim.

node-effects-wobble = Falowanie

node-effects-the-characters-rise-and-fall = Porusza znakami w górę i w dół jak falą, po jednej linijce na znak i krok klatkowy.

node-effects-bounce = Podskok

node-effects-each-character-jumps-up-after = Kolejno podrzuca każdy znak do góry i częściowo go opuszcza, jak myaa.Bounce.

node-effects-focus-lines = Linie skupienia

node-effects-spikes-at-random-angles-around = Rysuje kolce pod losowymi kątami wokół linijki, odrysowywane w każdym kroku klatkowym.

node-effects-grain = Ziarno

node-effects-random-characters-in-the-grain = Nakłada dwukolorowe losowe znaki czcionką Grain na każdą literę. Wymaga czcionki Grain.

node-effects-chromatic-aberration = Aberracja chromatyczna

node-effects-two-coloured-copies-offset-either = Umieszcza dwie kolorowe kopie przesunięte po obu stronach za linijką.

node-effects-random-move = Losowy ruch

node-effects-the-line-moves-from-its = Przesuwa linijkę do losowego punktu w wybranej odległości.

node-effects-karaoke-to-alpha = Karaoke na alfę

node-effects-each-syllable-appears-at-its = Odsłania każdą sylabę w jej czasie karaoke i pozostawia ją widoczną do końca linijki.

node-effects-deleted-node-s =
    { $count ->
        [one] Usunięto { $count } węzeł
        [few] Usunięto { $count } węzły
       *[other] Usunięto { $count } węzłów
    }

node-effects-a-graph-name-can-t = Nazwa grafu nie może być pusta, zaczynać ani kończyć się spacją, kończyć kropką ani zawierać „karaoke”, przecinka, cudzysłowów, znaków sterujących lub / \ : * ? < > |.

node-effects-another-graph-in-this-file = Inny graf w tym pliku ma już tę nazwę.

node-effects-copy-dbdb9455 = { $arg1 } (kopia)

# Shown in the Node effects mode bar after exporting a graph containing a Build node; %n is the number of template lines added
node-effects-exported-template-line-s-text =
    { $count ->
        [one] Wyeksportowano { $count } linijkę szablonu. Tekst jest mierzony czcionkami HikariSub; w Aegisubie fragmenty mogą układać się nieco inaczej.
        [few] Wyeksportowano { $count } linijki szablonu. Tekst jest mierzony czcionkami HikariSub; w Aegisubie fragmenty mogą układać się nieco inaczej.
       *[other] Wyeksportowano { $count } linijek szablonu. Tekst jest mierzony czcionkami HikariSub; w Aegisubie fragmenty mogą układać się nieco inaczej.
    }

node-effects-deleted = Usunięto „{ $arg1 }”

node-effects-deleted-and-its-line-s =
    { $count ->
        [one] Usunięto „{ $arg1 }” i jego { $count } linijkę
        [few] Usunięto „{ $arg1 }” i jego { $count } linijki
       *[other] Usunięto „{ $arg1 }” i jego { $count } linijek
    }

node-effects-karaok-templates = Szablony karaOK

node-effects-uses-karaok-template-syntax-runs = Używa składni szablonów karaOK. Działa w HikariSub; w Aegisubie wymaga templatera karaOK.

node-effects-aegisub-3-2-2-templates = Szablony Aegisub 3.2.2

node-effects-text-outlines = Kontury tekstu

node-effects-each-syllable-is-drawn-as = Zamienia każdą sylabę w pusty kontur wektorowy, który pogrubia się podczas śpiewania.

node-effects-striped-letters = Litery w paski

node-effects-each-syllable-s-letters-are = Tnie litery każdej sylaby na cienkie poziome paski, które pojawiają się podczas śpiewania.

node-effects-noise-fill = Wypełnienie szumem

node-effects-noise-fill-summary = Wypełnia tekst każdej linijki miękkim czteroodcieniowym szumem od niebieskiego do białego, po jednej linijce na odcień.

node-effects-striped-text = Tekst w paski

node-effects-striped-text-summary = Wypełnia tekst każdej linijki skośnymi dwukolorowymi paskami, po jednej linijce na kolor.

node-effects-for-karaoke-lines = Dla linijek karaoke

node-effects-for-selected-lines = Dla zaznaczonych linijek

node-effects-step-down = Zmniejsz

node-effects-step-up = Zwiększ

node-effects-manage-library-db06d733 = Zarządzaj biblioteką…

node-effects-manage-library-af352ef4 = Zarządzaj biblioteką

node-effects-delete-from-the-library-83750e71 = Usuń z biblioteki

node-effects-delete-from-the-library-691a8b98 = Usunąć „{ $arg1 }” z biblioteki?

node-effects-files-that-use-it-keep = Pliki, które go używają, zachowają własną kopię.

node-effects-this-project-already-has-rename = Ten projekt ma już „{ $arg1 }”. Zmień nazwę jednego z nich przed przeniesieniem.

node-effects-yours-already-has-rename-one = Twoja biblioteka ma już „{ $arg1 }”. Zmień nazwę jednego z nich przed przeniesieniem.

node-effects-saved-graphs = Zapisane grafy

node-effects-move-to-yours = Przenieś do Twoich

node-effects-move-to-project = Przenieś do projektu

node-effects-close-6ea9454a = Zamknij

node-effects-saved-to-this-project-s = Zapisano w bibliotece tego projektu

node-effects-saved-to-your-library = Zapisano w Twojej bibliotece

node-effects-couldn-t-save-to-the = Nie udało się zapisać „{ $arg1 }” w bibliotece.

node-effects-couldn-t-move = Nie udało się przenieść „{ $arg1 }”.

node-effects-another-graph-in-this-library = Inny graf w tej bibliotece ma już tę nazwę.

node-effects-saved-in-this-project-s =
    { $count ->
        [one] Zapisany w bibliotece tego projektu. Wstawia { $count } węzeł jako grupę.
        [few] Zapisany w bibliotece tego projektu. Wstawia { $count } węzły jako grupę.
       *[other] Zapisany w bibliotece tego projektu. Wstawia { $count } węzłów jako grupę.
    }

node-effects-saved-in-your-library-its =
    { $count ->
        [one] Zapisany w Twojej bibliotece. Wstawia { $count } węzeł jako grupę.
        [few] Zapisany w Twojej bibliotece. Wstawia { $count } węzły jako grupę.
       *[other] Zapisany w Twojej bibliotece. Wstawia { $count } węzłów jako grupę.
    }

# %1 is the plugin's name
node-effects-from-the-plugin-its-node =
    { $count ->
        [one] Z wtyczki { $arg1 }. Wstawia { $count } węzeł jako grupę.
        [few] Z wtyczki { $arg1 }. Wstawia { $count } węzły jako grupę.
       *[other] Z wtyczki { $arg1 }. Wstawia { $count } węzłów jako grupę.
    }

node-effects-frame-title = Tytuł ramki

node-effects-tag = Tag { $arg1 }

node-effects-show-as-input = Pokaż jako wejście

node-effects-remove-tag = Usuń tag { $arg1 }

node-effects-left = Lewa

node-effects-top = Góra

node-effects-right = Prawa

node-effects-bottom = Dół

node-effects-drawing-commands = Polecenia rysunku

node-effects-add-a-tag = Dodaj tag

node-effects-lua-nodes-run-without-a-complete = Węzły Lua działają w tym systemie bez pełnej piaskownicy: { $arg1 }

node-effects-image-cannot-export = Nie można wyeksportować do linijek szablonu: templater nie może odczytywać plików obrazów.
