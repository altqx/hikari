node-effects-bypassed-passes-nothing-through = „{ $arg1 }” pominięty: nic nie przekazuje dalej

node-effects-bypassed-passes-through = „{ $arg1 }” pominięty: przekazuje dalej { $arg2 }

node-effects-minimap = Minimapa

node-effects-undo = Cofnij

node-effects-that-node-doesn-t-fit = Ten węzeł nie pasuje do tego połączenia.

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

node-effects-node-name = Nazwa węzła

node-effects-insert-a-node-here-d7b7673c = Wstaw tu węzeł

node-effects-tags = Tagi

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

node-effects-no-node-fits-this-wire = Żaden węzeł nie pasuje do tego połączenia.

node-effects-move = przejdź

node-effects-add = dodaj

node-effects-add-and-keep-open = dodaj i nie zamykaj

node-effects-close-1793b949 = zamknij

node-effects-nodes-927e4992 =
    { $count ->
        [one] { $count } węzeł typu { $arg1 }
        [few] { $count } węzły typu { $arg1 }
       *[other] { $count } węzłów typu { $arg1 }
    }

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

node-effects-no-input-can-take-this = Żadne wejście nie przyjmie tego wyjścia.

node-effects-no-output-can-feed-this = Żadne wyjście nie zasili tego wejścia.

# Removes the frame but keeps the nodes in it
node-effects-delete-the-frame = Usuń ramkę

node-effects-values-from-the-last-run = Wartości z ostatniego uruchomienia są widoczne tylko dla jednego węzła naraz.

node-effects-problems-266ce18e = Problemy

node-effects-mixed = Różne

# Read out by screen readers for a Node panel field whose value isn't the node's default
node-effects-changed-from-the-default = Zmieniono względem wartości domyślnej

node-effects-reset-to-the-default = Przywróć domyślne

# Selects and centres the node a wired input comes from
node-effects-go-to = Przejdź do “{ $arg1 }”

node-effects-default = Domyślne

# The axis after a point's coordinate in the Node panel
node-effects-x = x

node-effects-y = y

node-effects-pick-on-the-video = Wskaż na wideo

# A field's range in the Node panel, and the refusal of a smaller value: "At least 1"
node-effects-at-least = Co najmniej { $arg1 }

# A field's range in the Node panel, and the refusal of a larger value: "At most 400"
node-effects-at-most = Najwyżej { $arg1 }

# A refused value in the Node panel: "Between 10 and 400"
node-effects-between-and = Od { $arg1 } do { $arg2 }

# A unit after a number in the Node panel: pixels
node-effects-px = px

node-effects-enter-a-number = Wpisz liczbę

node-effects-enter-x-and-y-as = Wpisz X i Y jako liczby

node-effects-enter-a-colour-as-rrggbb = Wpisz kolor w formacie #RRGGBB

node-effects-enter-a-name = Wpisz nazwę

node-effects-use-only-letters-digits-and = Używaj tylko liter, cyfr, _ i -

# A refused node name: “fade” is the name another node has
node-effects-another-node-is-called = Inny węzeł ma już nazwę “{ $arg1 }”.

# Writes the PlayRes the preview uses into a file that has none; %1×%2 is the size
node-effects-set-to = Ustaw { $arg1 }×{ $arg2 }

node-effects-nothing-runs-until-you-trust = Nic się nie uruchomi, dopóki nie zaufasz kodowi Lua tego pliku: wybierz Podgląd w powiadomieniu powyżej.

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

node-effects-text-actor-or-time = Tekst, aktor lub czas

node-effects-chosen = Wybrane

node-effects-show = Pokaż

# Ticks every Line of the Style the list shows, such as "Choose all Sign"
node-effects-choose-all-766aaa84 = Wybierz wszystkie

node-effects-choose-all-8a2a5b8c = Wybierz wszystkie { $arg1 }

node-effects-clear = Oczyść

node-effects-use-the-grid-s-selection = Użyj zaznaczenia z listy napisów

node-effects-line-1024d166 = Linijka { $arg1 }

node-effects-rename-194fe08b = Zmień nazwę…

node-effects-replace-in-this-project-s = Zastąpić “{ $arg1 }” w bibliotece tego projektu?

node-effects-replace-in-your-library = Zastąpić “{ $arg1 }” w Twojej bibliotece?

node-effects-replace = Zamień

# Opens Source lines; %n is how many Lines the graph runs on
node-effects-sources-chosen-line-s =
    { $count ->
        [one] Źródła: { $count } wybrana linijka
        [few] Źródła: { $count } wybrane linijki
       *[other] Źródła: { $count } wybranych linijek
    }

node-effects-the-file-changed-while-applying = Plik zmienił się w trakcie stosowania; nic nie zmieniono.

node-effects-apply-again = Zastosuj ponownie

node-effects-apply-to-the-chosen-lines = Zastosuj do wybranych linijek

node-effects-keeps-a-copy-in-the = Zachowuje kopię w folderze .hikari projektu, dostępną dla każdego, kto otworzy projekt.

node-effects-runs-on-every-karaoke-line = Działa na każdej linijce karaoke w stylu grafu, wybranej lub nie.

# Heads the node effects' problems list; %n is how many problems the graph has
node-effects-problem-s-apply-waits-until =
    { $count ->
        [one] { $count } problem · Zastosowanie czeka na ich poprawienie
        [few] { $count } problemy · Zastosowanie czeka na ich poprawienie
       *[other] { $count } problemów · Zastosowanie czeka na ich poprawienie
    }

node-effects-more-options = Więcej opcji

node-effects-apply-to-the-line-at = Zastosuj do linijki w miejscu odtwarzania

node-effects-cancel = Anuluj

node-effects-rename-6e69cb43 = Zmień nazwę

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

node-effects-gradient-strips = Paski gradientu

node-effects-each-line-cut-into-eight = Każda linijka pocięta na osiem pasków, w kolorach od różowego do niebieskiego.

node-effects-ring-of-copies = Pierścień kopii

node-effects-eight-copies-of-each-syllable = Osiem kopii każdej sylaby na okręgu wokół niej, każda obrócona według swojego miejsca, gdy sylaba jest śpiewana.

node-effects-particle-burst = Wybuch cząsteczek

node-effects-twelve-copies-of-each-syllable = Dwanaście kopii każdej sylaby wylatuje w losowe miejsca wokół niej i znika.

node-effects-audio-pulse = Puls dźwięku

node-effects-each-syllable-grows-with-how = Każda sylaba rośnie wraz z głośnością dźwięku, gdy jest śpiewana. Wymaga otwartego dźwięku.

node-effects-deleted-node-s =
    { $count ->
        [one] Usunięto { $count } węzeł
        [few] Usunięto { $count } węzły
       *[other] Usunięto { $count } węzłów
    }

node-effects-deleted = Usunięto “{ $arg1 }”

node-effects-deleted-and-its-line-s =
    { $count ->
        [one] Usunięto “{ $arg1 }” i jego { $count } linijkę
        [few] Usunięto “{ $arg1 }” i jego { $count } linijki
       *[other] Usunięto “{ $arg1 }” i jego { $count } linijek
    }

node-effects-step-down = Zmniejsz

node-effects-step-up = Zwiększ

node-effects-manage-library-db06d733 = Zarządzaj biblioteką…

node-effects-manage-library-af352ef4 = Zarządzaj biblioteką

node-effects-delete-from-the-library-83750e71 = Usuń z biblioteki

node-effects-delete-from-the-library-691a8b98 = Usunąć “{ $arg1 }” z biblioteki?

node-effects-files-that-use-it-keep = Pliki, które go używają, zachowają własną kopię.

node-effects-this-project-already-has-rename = W tym projekcie jest już “{ $arg1 }”. Zmień nazwę jednego z nich, a potem go przenieś.

node-effects-yours-already-has-rename-one = W Twoich jest już “{ $arg1 }”. Zmień nazwę jednego z nich, a potem go przenieś.

node-effects-saved-graphs = Zapisane grafy

node-effects-move-to-yours = Przenieś do Twoich

node-effects-move-to-project = Przenieś do projektu

node-effects-close-6ea9454a = Zamknij

node-effects-saved-to-this-project-s = Zapisano w bibliotece tego projektu

node-effects-saved-to-your-library = Zapisano w Twojej bibliotece

node-effects-another-graph-in-this-library = Inny graf w tej bibliotece ma już tę nazwę.

node-effects-saved-in-this-project-s =
    { $count ->
        [one] Zapisany w bibliotece tego projektu. Jego { $count } węzeł jest wstawiany jako jedna grupa.
        [few] Zapisany w bibliotece tego projektu. Jego { $count } węzły są wstawiane jako jedna grupa.
       *[other] Zapisany w bibliotece tego projektu. Jego { $count } węzłów jest wstawianych jako jedna grupa.
    }

node-effects-saved-in-your-library-its =
    { $count ->
        [one] Zapisany w Twojej bibliotece. Jego { $count } węzeł jest wstawiany jako jedna grupa.
        [few] Zapisany w Twojej bibliotece. Jego { $count } węzły są wstawiane jako jedna grupa.
       *[other] Zapisany w Twojej bibliotece. Jego { $count } węzłów jest wstawianych jako jedna grupa.
    }

# %1 is the plugin's name
node-effects-from-the-plugin-its-node =
    { $count ->
        [one] Źródło grafu: wtyczka { $arg1 }. Jego { $count } węzeł jest wstawiany jako jedna grupa.
        [few] Źródło grafu: wtyczka { $arg1 }. Jego { $count } węzły są wstawiane jako jedna grupa.
       *[other] Źródło grafu: wtyczka { $arg1 }. Jego { $count } węzłów jest wstawianych jako jedna grupa.
    }

node-effects-frame-title = Tytuł ramki
