hss-not-saved = Nie zapisano: format .hss nie może zapisać wszystkiego w tym dokumencie. Plik na dysku pozostał bez zmian.

hss-not-saved-read-only = Nie zapisano: plik jest tylko do odczytu.

hss-not-saved-other-format = Nie zapisano: dokument .hss zapisuje się tylko jako .hss. Dla innych formatów użyj Eksportuj.

hss-not-saved-file = Nie zapisano: nie udało się zapisać { $file }. Plik na dysku pozostał bez zmian.

hss-not-saved-unreadable = Nie zapisano: nie udało się zweryfikować wygenerowanego pliku .hss. Plik na dysku pozostał bez zmian.

hss-not-saved-no-ids = Nie zapisano: nie udało się wygenerować identyfikatorów dla nowych linijek. Plik na dysku pozostał bez zmian.

hss-path-not-in-file = Tych ścieżek nie można zapisać w .hss i nie zostaną przeniesione z plikiem:

hss-files-out-of-reach = Z nowego folderu ten plik .hss nie ma dostępu do tych powiązanych plików, więc przy ponownym otwarciu będzie brakować ich zawartości:

hss-lost-included-line = Linijka { $line } pochodzi z dołączonego pliku, więc nie można jej tutaj zmienić ani usunąć.

hss-lost-karaoke-line = Linijka { $line } należy do bloku karaoke, więc nie można jej tutaj zmienić.

hss-lost-group = Linijka { $line } ma strukturę grupy, której .hss nie może zapisać.

hss-lost-line = Linijka { $line } zmieniłaby się po ponownym wczytaniu.

hss-lost-included-order = Linijki z dołączonych plików zostały przeniesione.

hss-lost-included-style = Styl { $name } pochodzi z dołączonego pliku, więc nie można go tutaj usunąć.

hss-lost-style = Styl „{ $name }” zmieniłby się po ponownym wczytaniu.

hss-lost-twin-style = Powtórzony styl „{ $name }”: .hss dopuszcza tylko jeden. Zmień nazwę lub usuń jeden z nich.

hss-lost-style-order = Nie można zachować kolejności stylów.

hss-lost-property = Nie można zachować właściwości skryptu „{ $name }”.

hss-lost-fonts = Nie można zachować załączonych czcionek i grafik.

hss-lost-section = Nie można zachować sekcji „{ $name }”.

hss-lost-record = Nie można zachować: { $name }

hss-lost-more =
    { $count ->
        [one] i jeszcze { $count }
        [few] i jeszcze { $count }
       *[other] i jeszcze { $count }
    }

hss-locked-lines = Pominięto te linijki, ponieważ należą do dołączonego pliku lub bloku karaoke:

hss-saved = Zapisano { $file }

hss-players-cant-open-hss = Odtwarzacze nie potrafią otwierać plików .hss.

hss-export-as = Eksportuj jako…

hss-always-write-an-ass = Zawsze zapisuj też .ass

hss-saved-without-ass = Zapisano { $file }, ale bez { $ass }

hss-ass-is-another-file = Plik { $ass } nie został wygenerowany z pliku .hss, więc pozostał bez zmian. Zmień jego nazwę lub przenieś go, aby zapisać tutaj skompilowany .ass.

hss-ass-was-changed = Plik { $ass } został zmieniony na zewnątrz, więc pozostał bez zmian.

hss-ass-not-written = Nie udało się zapisać { $ass }. Istniejący plik pozostał bez zmian.

hss-making-lines =
    { $count ->
        [one] Tworzenie { $count } linijki…
        [few] Tworzenie { $count } linijek…
       *[other] Tworzenie { $count } linijek…
    }

hss-stop-making-lines = Anuluj

hss-ass-not-made = Wiersz { $row } pliku { $file }: { $why }

hss-convert-title = Konwertuj do .hss

hss-convert-makes-beside = Tworzy { $hss } obok { $ass } i go otwiera.

hss-convert-makes = Tworzy { $hss } i go otwiera.

# Follows hss-convert-makes or hss-convert-makes-beside.
hss-convert-looks-same = Napisy wyglądają tak samo.

# Follows hss-convert-makes or hss-convert-makes-beside. The list under it has hss-convert-readings.
hss-convert-looks-same-otherwise = Napisy wyglądają tak samo, z wyjątkiem poniższych odczytów.

hss-convert-changes = Co się zmienia

hss-convert-notes =
    { $count ->
        [one] { $count } notatka QC zostaje zachowana jako notatka
        [few] { $count } notatki QC zostają zachowane jako notatki
       *[other] { $count } notatek QC zostaje zachowanych jako notatki
    }

hss-convert-groups =
    { $count ->
        [one] { $count } grupa otrzymuje własny blok
        [few] { $count } grupy otrzymują własne bloki
       *[other] { $count } grup otrzymuje własne bloki
    }

# Readings are the small text over karaoke syllables. An .ass file writes them after |, and # for one more highlight.
hss-convert-readings =
    { $count ->
        [one] { $count } linijka karaoke nie wyświetla już swoich odczytów (|) i znaczników podświetlenia (#) jako tekstu na wideo
        [few] { $count } linijki karaoke nie wyświetlają już swoich odczytów (|) i znaczników podświetlenia (#) jako tekstu na wideo
       *[other] { $count } linijek karaoke nie wyświetla już swoich odczytów (|) i znaczników podświetlenia (#) jako tekstu na wideo
    }

hss-convert-left-behind = Nie przeniesiono

hss-convert-everything = Wszystko zostaje przeniesione.

hss-convert-hidden-style = Powtórzony styl „{ $name }” nadpisany przez późniejszą definicję

hss-convert-file = Nieczytelny załączony plik { $name }

hss-convert-local-path = { $path } (.hss nie zapisuje ścieżek bezwzględnych)

hss-convert-unreachable = { $path } (poza zasięgiem folderu pliku .hss)

hss-convert-unused-extradata = Nieużywane extradata Aegisub

hss-convert-section = Sekcja { $name }

hss-convert-project-key = Ustawienie projektu { $name }

hss-convert-hikari-section = Dane starszej sekcji HikariSub

hss-convert-scripts = Skrypty wczytywane przy ponownym otwarciu .hss

hss-convert-scripts-ask = HikariSub pyta przed uruchomieniem skryptu, chyba że już ma zgodę.

hss-convert-delete = Usuń { $ass } po konwersji

hss-convert-commit = Zatwierdź obie zmiany razem: „{ $message }”

hss-convert-commit-message = Konwersja { $ass } do { $hss }

hss-convert-commit-only = Zatwierdza tylko te dwa pliki; pozostałe zmiany pozostają nietknięte.

hss-convert-not-committed = Nic nie zostało zatwierdzone.

hss-convert-convert = Konwertuj

hss-convert-other-name = Wybierz inną nazwę…

hss-converted = Skonwertowano do { $hss }

hss-convert-ass-stays = { $ass } nadal znajduje się w folderze.

hss-convert-ass-changed = { $ass } zmienił się od czasu odczytu, więc nie został usunięty.

hss-convert-not-confirmed = Nie udało się potwierdzić zapisu { $hss } na dysku, więc { $ass } nie został usunięty.

hss-file-appeared = Inny program utworzył ten plik w międzyczasie; nic nie zostało zapisane.

hss-convert-same-file = { $hss } wskazuje na { $ass }; nic nie zostało zapisane. Wybierz inną nazwę.

hss-convert-ass-not-deleted = Nie udało się przenieść { $ass } do kosza; plik pozostał w folderze.

hss-not-converted = Nie udało się skonwertować tego pliku. Nic nie zostało zapisane.

hss-convert-is-hss = To już jest plik .hss

hss-convert-only-ass = Konwertować można tylko plik .ass

hss-offer = Plik źródłowy HikariSub (.hss) przechowuje karaoke, efekty, notatki i grupy w czystym tekście przyjaznym dla Gita.

hss-offer-mkv = Zaimportowano napisy ASS z { $mkv }. Przenieść do pliku źródłowego HikariSub (.hss), aby wygodnie przechowywać karaoke, efekty, notatki i grupy w formacie przyjaznym dla Gita?

hss-offer-convert = Konwertuj do .hss…

hss-offer-not-now = Nie teraz

hss-bar-newer = Plik { $file } został utworzony przez nowszą wersję HikariSub i otwarty tylko do odczytu.

hss-bar-feature = Plik { $file } używa nieobsługiwanej funkcji „{ $name }”. Otwarto tylko do odczytu; eksport jest wyłączony.

hss-bar-errors =
    { $count ->
        [one] Plik { $file } ma { $count } błąd i został otwarty tylko do odczytu.
        [few] Plik { $file } ma { $count } błędy i został otwarty tylko do odczytu.
       *[other] Plik { $file } ma { $count } błędów i został otwarty tylko do odczytu.
    }

hss-bar-show-problems = Pokaż problemy

hss-bar-save-copy = Zapisz kopię…

hss-bar-templates =
    { $count ->
        [one] Ten plik ma { $count } szablon, który nie uruchomił się na tym komputerze, więc brakuje jego linijek.
        [few] Ten plik ma { $count } szablony, które nie uruchomiły się na tym komputerze, więc brakuje ich linijek.
       *[other] Ten plik ma { $count } szablonów, które nie uruchomiły się na tym komputerze, więc brakuje ich linijek.
    }

# A graph is a node effect
hss-bar-graphs =
    { $count ->
        [one] Ten plik ma { $count } graf z kodem Lua, który nie uruchomił się na tym komputerze, więc brakuje jego linijek.
        [few] Ten plik ma { $count } grafy z kodem Lua, które nie uruchomiły się na tym komputerze, więc brakuje ich linijek.
       *[other] Ten plik ma { $count } grafów z kodem Lua, które nie uruchomiły się na tym komputerze, więc brakuje ich linijek.
    }

hss-bar-templates-waiting =
    { $count ->
        [one] Ten plik ma { $count } szablon, który wymaga Twojej zgody na uruchomienie.
        [few] Ten plik ma { $count } szablony, które wymagają Twojej zgody na uruchomienie.
       *[other] Ten plik ma { $count } szablonów, które wymagają Twojej zgody na uruchomienie.
    }

hss-bar-graphs-waiting =
    { $count ->
        [one] Ten plik ma { $count } graf z kodem Lua, który wymaga Twojej zgody na uruchomienie.
        [few] Ten plik ma { $count } grafy z kodem Lua, które wymagają Twojej zgody na uruchomienie.
       *[other] Ten plik ma { $count } grafów z kodem Lua, które wymagają Twojej zgody na uruchomienie.
    }

hss-bar-templates-and-graphs = Ten plik ma szablony i grafy z kodem Lua, które nie uruchomiły się na tym komputerze, więc brakuje ich linijek.

hss-bar-templates-and-graphs-waiting = Ten plik ma szablony i grafy z kodem Lua, które wymagają Twojej zgody na uruchomienie.

hss-bar-run-templates = Uruchom szablony

hss-bar-run-graphs = Uruchom grafy

hss-bar-run-templates-and-graphs = Uruchom szablony i grafy

hss-run-lua-title = Uruchomić kod Lua z tego pliku?

hss-run-lua-text = Uruchom go tylko wtedy, gdy ufasz źródłu tego pliku.

hss-copy-saved = Zapisano kopię jako { $file }

hss-copy-stays-open = Ta zakładka nadal pokazuje { $file }.

hss-copy-over-open = Ten plik jest otwarty w innej zakładce i nie został zastąpiony. Wybierz inną nazwę.

hss-copy-not-written = Nie udało się zapisać kopii. Istniejący plik pozostał bez zmian.

hss-problem-include-cycle = Cykliczne dołączanie między plikami.

hss-problem-not-utf8 = Plik nie jest poprawnym UTF-8.

hss-problem-too-large = Plik przekracza maksymalny rozmiar .hss.

hss-problem-first-line = Pierwszy wiersz musi brzmieć „HikariSub Source 1”.

hss-problem-newer-version = Utworzono w nowszej wersji HikariSub.

hss-problem-unknown-feature = Wymaga nieobsługiwanej funkcji „{ $name }”.

hss-problem-text-format = Nieobsługiwany format tekstu „{ $name }”.

hss-problem-git-conflict = Nierozwiązany konflikt Git.

hss-problem-syntax = Nieprawidłowa składnia .hss.

hss-problem-needs-value = „{ $key }” wymaga wartości.

hss-problem-no-body = „{ $key }” przyjmuje wartość w tym samym wierszu.

hss-problem-id = „{ $value }” nie jest poprawnym identyfikatorem.

hss-problem-same-id = Powtórzony identyfikator { $id }.

hss-problem-no-such-id = „{ $key }” odwołuje się do brakującego identyfikatora { $id }.

hss-problem-repeated = Powtórzone pole „{ $key }”.

hss-problem-time = „{ $value }” nie jest poprawnym czasem.

hss-problem-negative-time = Czas { $value } nie może być ujemny.

hss-problem-value = Nieprawidłowa wartość „{ $value }” dla „{ $key }”.

hss-problem-missing = Brakuje pola „{ $key }”.

hss-problem-same-style = Powtórzony styl „{ $name }”.

hss-problem-same-plugin = Wtyczka „{ $name }” ma powtórzone bloki.

hss-problem-default-editions = Tylko jedna edycja może być domyślna.

hss-problem-two-effects = Inny blok już generuje linijki z { $id }. Najpierw go utrwal, aby zastosować oba.

hss-problem-two-effects-on-line = Inny blok już generuje linijki z linijki { $line }. Najpierw go utrwal, aby zastosować oba.

hss-problem-chapter-parent = Rozdział nie może być zagnieżdżony sam w sobie.

hss-problem-chapter-end = Rozdziały edycji uporządkowanej wymagają czasu końcowego.

hss-problem-syllable-order = Sylaba zaczyna się przed poprzednią sylabą.

hss-problem-syllable-end = Sylaba zaczyna się po zakończeniu bloku karaoke.

hss-problem-empty-end = „{ $key }” kończy się pustym wierszem.

hss-problem-no-text = Ta linijka nie ma tekstu.

hss-problem-text-last = Tekst musi wystąpić raz, po wszystkich innych polach.

hss-problem-unknown = Nieznane pole „{ $name }”.

hss-problem-playres = Rozdzielczość skryptu różni się od pliku, który go dołącza.

hss-problem-chapters-dropped = Rozdziały z tego dołączonego pliku są pomijane.

hss-problem-change-without-line = To nadpisanie nie pasuje już do żadnej wygenerowanej linijki i jest pomijane, ale pozostaje w pliku.

hss-problem-script-path = ASS nie może odwoływać się do { $file }; pominięto skrypt.

hss-problem-script-found = Znaleziono skrypt { $file } obok pliku.

# Why a template, graph, effect or motion block made no Lines, after “Couldn’t make lines · ”
hss-failure-lua = Wykonywanie Lua nie jest jeszcze dozwolone

hss-failure-stopped = Zatrzymano

hss-failure-not-supported = Nieobsługiwane w tej wersji HikariSub

hss-failure-frame-times = Wymaga czasów klatek wideo

hss-failure-too-many-lines = Generuje zbyt wiele linijek. Zmniejsz liczbę powtórzeń pętli lub zastosuj do mniejszej liczby sylab.

hss-failure-field = Pole „{ $key }” jest puste lub nieprawidłowe

hss-failure-too-many-frames = Linijka obejmuje zbyt wiele klatek lub kończy się zbyt późno

hss-failure-gradient-points = Punkty „from” i „to” muszą być różne

hss-generated-lines = Wygenerowane linijki

# { $line } is the number of the source line
hss-bake-bar = Wygenerowano z linijki { $line }.

hss-bake-bar-edit = Edytuj linijkę { $line }

# Keeps the line generated and stores the change beside its source
hss-bake-bar-change = Zmień tylko tę linijkę

# In the place of “Change only this line” after Delete: it does so at once
hss-bake-bar-leave-out = Pomiń tylko tę linijkę

hss-bake-bar-bake = Utrwal w zwykłych linijkach

hss-generated-bake = Utrwal

hss-generated-bake-all = Utrwal wszystko

hss-generated-reroll = Wylosuj ponownie

hss-generated-reroll-all = Wylosuj wszystko ponownie

hss-reroll-previews = Wylosuj ponownie…

hss-reroll-title = Wylosuj ponownie

hss-reroll-choose = Wybierz wariant albo naciśnij Esc, aby zachować obecny.

hss-reroll-try = Próba { $number }

# In the place of a picture that isn’t there yet
hss-reroll-making = Tworzenie…

# Said instead of a small picture of how generated lines will look
hss-picture-not-drawn = Nie udało się wyrenderować podglądu.

hss-reroll-six-more = Jeszcze sześć

hss-reroll-also-changes =
    { $count ->
        [one] { $count } inna linijka współdzieli ten efekt i zmieni się razem z nim.
        [few] { $count } inne linijki współdzielą ten efekt i zmienią się razem z nim.
       *[other] { $count } innych linijek współdzieli ten efekt i zmieni się razem z nim.
    }

hss-reroll-all-alike = Wszystkie warianty wyglądają identycznie; ten efekt nie używa losowości.

hss-gallery-open = Szablony karaoke…

hss-gallery-title = Szablony karaoke

hss-gallery-this-file = W tym pliku

hss-gallery-yours = Twoje szablony

hss-gallery-shipped = Z HikariSub

hss-gallery-plugins = Z wtyczek

hss-gallery-of-style = Szablony stylu { $style }

hss-gallery-in-use = W użyciu

hss-gallery-keeps = Styl { $style } ma teraz te szablony.

hss-gallery-changes =
    { $count ->
        [one] Dotyczy stylu „{ $style }”: zmieni się { $count } linijka karaoke.
        [few] Dotyczy stylu „{ $style }”: zmienią się { $count } linijki karaoke.
       *[other] Dotyczy stylu „{ $style }”: zmieni się { $count } linijek karaoke.
    }

hss-gallery-replaces =
    { $count ->
        [one] Zastępuje { $count } istniejący szablon.
        [few] Zastępuje { $count } istniejące szablony.
       *[other] Zastępuje { $count } istniejących szablonów.
    }

hss-gallery-removes-graphs =
    { $count ->
        [one] Usuwa { $count } graf węzłów dla tego karaoke: { $names }.
        [few] Usuwa { $count } grafy węzłów dla tego karaoke: { $names }.
       *[other] Usuwa { $count } grafów węzłów dla tego karaoke: { $names }.
    }

hss-gallery-stays =
    { $count ->
        [one] { $count } współdzielony lub dołączony szablon pozostaje nietknięty.
        [few] { $count } współdzielone lub dołączone szablony pozostają nietknięte.
       *[other] { $count } współdzielonych lub dołączonych szablonów pozostaje nietkniętych.
    }

hss-gallery-graphs-stay =
    { $count ->
        [one] { $count } graf węzłów pozostaje i nadal generuje linijki.
        [few] { $count } grafy węzłów pozostają i nadal generują linijki.
       *[other] { $count } grafów węzłów pozostaje i nadal generuje linijki.
    }

hss-gallery-apply = Zastosuj

hss-gallery-loop = Zapętl linijkę

hss-gallery-save-ask = Zapisz w swoich szablonach…

hss-gallery-save = Zapisz

hss-gallery-name = Nazwa

hss-gallery-name-empty = Wpisz nazwę.

hss-gallery-name-taken = Szablon o tej nazwie już istnieje.

hss-gallery-not-saved = Nie udało się zapisać w folderze użytkownika.

hss-gallery-delete-ask = Usuń…

hss-gallery-delete = Usuń

hss-gallery-delete-title = Usunąć ten szablon?

hss-gallery-delete-text = Usuwa „{ $title }” z Twoich szablonów. Pliki, które już go używają, zachowają swoją kopię.

hss-gallery-not-deleted = Nie udało się usunąć szablonu.

hss-gallery-holds-lua = Zawiera kod Lua stron trzecich i nie został jeszcze uruchomiony.

hss-gallery-run-ask = Uruchom i pokaż…

hss-gallery-run = Uruchom i pokaż

hss-gallery-run-title = Uruchomić kod Lua tego szablonu?

hss-gallery-run-text = Uruchom „{ $title }” tylko wtedy, gdy ufasz jego pochodzeniu.

hss-gallery-no-karaoke = Ten plik nie zawiera linijek karaoke

# The undo step of applying a template from the gallery
hss-gallery-step = Zastosuj szablony karaoke

hss-generated-remove = Usuń efekt

hss-generated-undo = Cofnij

hss-change-line = Zmień tylko tę linijkę

# In the menu of a generated line: opens a window
hss-change-line-menu = Zmień tylko tę linijkę…

# { $line } is the number of the source line
hss-change-stays = Wygenerowano z linijki { $line }. Twoja zmiana zostanie zachowana po ponownym wygenerowaniu linijek.

hss-change-text = Tekst

hss-change-start = Początek

hss-change-end = Koniec

hss-change-layer = Warstwa

hss-change-style = Styl

# The button that applies what was typed
hss-change-apply = Zmień

hss-change-leave-out = Pomiń tę linijkę

# Undo step
hss-change-step-leave-out = Pomiń jedną wygenerowaną linijkę

hss-undo-this-change = Cofnij tę zmianę

# Takes back every change the user made in single lines that this line makes, also the lines left out
hss-undo-its-changes = Cofnij zmiany w wygenerowanych linijkach

hss-change-not-ready = Nie zmieniono: wygenerowane linijki nie są jeszcze gotowe. Spróbuj ponownie za chwilę.

hss-change-moved = Nie zmieniono: linijki zostały wygenerowane ponownie i ten indeks wskazuje teraz inną linijkę. Spróbuj ponownie.

hss-change-stale = Nie zmieniono: linijka uległa zmianie. Otwórz to okno ponownie i spróbuj jeszcze raz.

hss-change-no-place = Tej wygenerowanej linijki nie można edytować osobno, ponieważ jej generator nie nadaje stabilnych kluczy. Zamiast tego ją utrwal.

# Changes the user made in single generated lines
hss-changes-left-out =
    { $count ->
        [one] Odrzucono { $count } nadpisanie wygenerowanej linijki. Cofnij przywraca je.
        [few] Odrzucono { $count } nadpisania wygenerowanych linijek. Cofnij przywraca je.
       *[other] Odrzucono { $count } nadpisań wygenerowanych linijek. Cofnij przywraca je.
    }

hss-edit-gradient = Edytuj gradient…

hss-edit-layers = Edytuj warstwy…

hss-edit-motion = Edytuj ruch…

hss-edit-graph = Edytuj graf węzłów…

hss-edit-template = Edytuj szablon…

hss-remove-gradient = Usuń gradient

hss-remove-layers = Usuń warstwy

hss-remove-frames = Usuń klatki

hss-remove-motion = Usuń ruch

hss-bar-ass-was-changed = Plik { $ass } został zmieniony na zewnątrz. Ponowne wygenerowanie linijek nadpisze te zmiany.

hss-bar-bake-the-edits = Utrwal zmiany

hss-bar-make-them-again = Wygeneruj ponownie…

hss-make-the-lines-again = Wygenerować linijki ponownie?

hss-changes-in-the-ass-are-lost = Zewnętrzne zmiany w { $ass } zostaną utracone.

hss-make-them-again = Wygeneruj ponownie

hss-baked-lines =
    { $count ->
        [one] Utrwalono { $count } linijkę
        [few] Utrwalono { $count } linijki
       *[other] Utrwalono { $count } linijek
    }

# Shown under “Baked 97 lines”
hss-baked-left =
    { $count ->
        [one] { $count } źródło pozostało wygenerowane (jeszcze niegotowe lub w dołączonym pliku).
        [few] { $count } źródła pozostały wygenerowane (jeszcze niegotowe lub w dołączonym pliku).
       *[other] { $count } źródeł pozostało wygenerowanych (jeszcze niegotowe lub w dołączonym pliku).
    }

# Shown under “Baked 97 lines” after “Bake the edits”. { $ass } is the .ass file that was edited
hss-edits-left-in-includes =
    { $count ->
        [one] { $count } źródło w dołączonym pliku nie zostało utrwalone. Zewnętrzne zmiany w jego linijkach w { $ass } zostaną utracone przy ponownej kompilacji.
        [few] { $count } źródła w dołączonych plikach nie zostały utrwalone. Zewnętrzne zmiany w ich linijkach w { $ass } zostaną utracone przy ponownej kompilacji.
       *[other] { $count } źródeł w dołączonych plikach nie zostało utrwalonych. Zewnętrzne zmiany w ich linijkach w { $ass } zostaną utracone przy ponownej kompilacji.
    }

hss-hide-in-the-preview = Ukryj w podglądzie

hss-update-rules = Zaktualizuj reguły

hss-update-rules-title = Zaktualizować reguły?

hss-update-rules-text = Wygenerowane linijki mogą się nieznacznie zmienić. Tę operację można cofnąć.

hss-generated-included = Nie utrwalono: linijka { $line } pochodzi z dołączonego pliku. Utrwal ją w tamtym pliku.

hss-generated-nothing = Nic nie zmieniono: linijka { $line } nie ma wygenerowanych linijek.

hss-generated-nothing-to-bake = Nic nie zmieniono: ten plik nie ma wygenerowanych linijek.

hss-generated-not-ready = Nie utrwalono: niektóre wygenerowane linijki nie są jeszcze gotowe. Nic nie zostało zmienione.

hss-generated-read-only = Ten plik jest tylko do odczytu.

hss-generated-no-seed = Nic nie zmieniono: nie udało się wygenerować ziarna losowości.

hss-only-in-hss = Tylko plik .hss posiada te elementy.

hss-generated-none = Ten plik nie ma generatorów.

hss-generated-none-selected = Zaznaczone linijki nie mają generatorów.

hss-rules-are-newest = Już używany jest najnowszy poziom reguł.

hss-edits-not-baked = Nie udało się utrwalić zmian

hss-file-and-ass-are-unchanged = Pliki .hss i .ass pozostały bez zmian.

hss-bar-no-include = Brakuje dołączonego pliku { $file }; jego linijki i style są pomijane.

hss-bar-include-unused = Nie można użyć dołączonego pliku { $file }; jego linijki i style są pomijane. { $why }

hss-bar-find-file = Znajdź plik…

hss-bar-remove-include = Usuń z tego pliku

hss-include-not-changed = Nic nie zmieniono. { $why }

hss-include-must-be-inside = Dołączone pliki muszą znajdować się w folderze projektu.

hss-include-stale = Dokument uległ zmianie. Spróbuj ponownie.

# A line group of a .hss file whose lines aren't all next to each other
hss-problem-group-split = Grupa „{ $name }” jest rozdzielona.

# Brings the parts of a split line group together
hss-move-together = Przenieś razem

hss-step-find-include = Znajdź dołączony plik

hss-step-remove-include = Usuń dołączony plik

hss-problem-unreadable = Nie można odczytać tego pliku.

hss-problem-no-file = Nie znaleziono pliku: { $file }.

hss-problem-full-path = { $file } to ścieżka bezwzględna. Użyj ścieżki względnej wobec pliku .hss.

hss-problem-outside = { $file } znajduje się poza folderem projektu i nie zostanie odczytany.

hss-problem-not-a-file = { $file } nie jest plikiem.

hss-problem-includes-too-large = Zbyt wiele lub zbyt duże dołączone pliki.

hss-problem-id-in-two-files = Powtórzony identyfikator { $id } w { $first } i { $second }.

hss-bar-other-frames = To wideo ma { $now } klatek; napisy mają timing pod { $was }.

hss-bar-other-rate = To wideo ma { $now } fps; napisy mają timing pod { $was } fps.

hss-bar-other-length = To wideo trwa { $now }; napisy mają timing pod { $was }.

hss-bar-use-this-video = Użyj tego wideo

hss-bar-open-another-video = Otwórz inne wideo…

hss-bar-local-video = { $file } znajduje się poza folderem projektu. Zapamiętano tylko lokalnie, bez zapisywania w pliku .hss.

hss-bar-choose-another-video = Wybierz inne wideo…

hss-compile-warning = Ostrzeżenie: { $text }

hss-compile-no-format = Nie można określić formatu na podstawie { $file }. Podaj --format.

hss-compile-only-for-ass = Opcja { $option } działa tylko dla ASS.

hss-compile-over-its-source = Ścieżka wyjściowa pokrywa się z plikiem źródłowym tego .hss; nic nie zapisano. Wybierz inną nazwę.

hss-compile-not-written = Nie udało się zapisać pliku. Istniejący plik pozostał bez zmian.

hss-compile-names-no-video = Ten blok wymaga czasów klatek wideo. Ustaw „video: ep01.mkv” w nagłówku .hss lub wyeksportuj z HikariSub.

hss-compile-video-unread = Nie można odczytać { $video } dla czasów klatek. Popraw nagłówek „video:” w .hss lub wyeksportuj z HikariSub.

hss-problem-cant-make-lines = Ten typ bloku nie obsługuje jeszcze generowania linijek.

hss-problem-lua-not-allowed = Wykonywanie Lua nie jest jeszcze dozwolone dla tego pliku.

hss-problem-lines-stopped = Anulowano generowanie linijek.

hss-problem-no-frame-times = Wymaga czasów klatek wideo. Otwórz powiązane wideo.

hss-problem-bad-field = Pole „{ $field }” jest puste lub nieprawidłowe.

hss-problem-script = Błąd skryptu tego bloku: { $text }

hss-problem-file-changed = { $file } zmienił się od ostatniego zapisu tego .hss.

hss-problem-font-not-found = Nie znaleziono czcionki „{ $name }” w pliku, wideo ani systemie; zmierzono z czcionką zastępczą.

hss-problem-video-not-read = Nie można odczytać { $video }, więc jego załączone czcionki nie zostały użyte. Popraw nagłówek „video:”.

hss-effect-not-split = Nie podzielono na klatki

hss-effect-other-generator = Inny efekt lub graf węzłów już generuje tu linijki. Najpierw go utrwal lub usuń.

hss-effect-not-a-line = Nie można dodać efektu do bloków karaoke, dołączonych linijek ani nagłówków grup.

hss-effect-not-saved = Nie można dodać tego efektu do tego pliku.

hss-slow-to-play =
    { $count ->
        [one] Wolne odtwarzanie: { $count } linijka
        [few] Wolne odtwarzanie: { $count } linijki
       *[other] Wolne odtwarzanie: { $count } linijek
    }

hss-slow-menu = Wolne odtwarzanie

hss-slow-detail = { $ms } ms/klatkę (limit { $budget } ms)

hss-slow-looking = Szukanie szybszych ustawień…

hss-slow-nothing-quicker = Żadne ustawienie tego nie przyspieszy

hss-slow-ignore = Nie ostrzegaj o tej linijce

hss-quicker-way = { $change }: oszczędza { $ms } ms/klatkę

hss-quicker-strips = Paski o szerokości { $to } zamiast { $from }

hss-quicker-spacing = Linie maski co { $to } zamiast { $from }

hss-quicker-glows =
    { $to ->
        [one] { $to } poświata zamiast { $from }
        [few] { $to } poświaty zamiast { $from }
       *[other] { $to } poświat zamiast { $from }
    }

hss-quicker-shadow =
    { $to ->
        [one] Cień w { $to } kroku zamiast { $from }
        [few] Cień w { $to } krokach zamiast { $from }
       *[other] Cień w { $to } krokach zamiast { $from }
    }

hss-quicker-shadow-steps =
    { $to ->
        [one] Cień w { $to } kroku
        [few] Cień w { $to } krokach
       *[other] Cień w { $to } krokach
    }

hss-quicker-loop =
    { $to ->
        [one] Pętla szablonu wykonuje się raz zamiast { $from } razy
        [few] Pętla szablonu wykonuje się { $to } razy zamiast { $from }
       *[other] Pętla szablonu wykonuje się { $to } razy zamiast { $from }
    }

hss-quicker-named-loop =
    { $to ->
        [one] Pętla „{ $name }” wykonuje się raz zamiast { $from } razy
        [few] Pętla „{ $name }” wykonuje się { $to } razy zamiast { $from }
       *[other] Pętla „{ $name }” wykonuje się { $to } razy zamiast { $from }
    }

hss-quicker-copies =
    { $to ->
        [one] Węzeł „{ $node }” tworzy { $to } kopię zamiast { $from }
        [few] Węzeł „{ $node }” tworzy { $to } kopie zamiast { $from }
       *[other] Węzeł „{ $node }” tworzy { $to } kopii zamiast { $from }
    }

hss-quicker-bar = Podgląd: { $change } ({ $ms } ms/klatkę, wcześniej { $before } ms).

hss-quicker-bar-others =
    { $count ->
        [one] Zmienia też { $count } inną linijkę źródłową.
        [few] Zmienia też { $count } inne linijki źródłowe.
       *[other] Zmienia też { $count } innych linijek źródłowych.
    }

hss-quicker-use = Użyj

hss-quicker-step = Przyspiesz odtwarzanie linijek

hss-quicker-stale = Dokument uległ zmianie. Spróbuj ponownie.

hss-problem-row-and-column = Wiersz { $row }, kolumna { $column }

hss-problem-in-line = w linijce { $line }

hss-problem-before-line = przed linijką { $line }

hss-problem-after-line = po linijce { $line }

hss-problem-include-has-error = { $file } ma błąd w wierszu { $row }, kolumna { $column }.

hss-problem-file-unreadable = Nie można odczytać { $file }.

hss-problem-id-missing = Brakuje identyfikatora.

hss-problem-time-missing = Brakuje czasu.

hss-copy-effect = Kopiuj efekt

hss-paste-effect = Wklej efekt

hss-effect-copied = Skopiowano efekt linijki { $line }

hss-no-effect-copied = Najpierw skopiuj efekt linijki

hss-effect-pasted =
    { $count ->
        [one] Wklejono efekt do { $count } linijki
        [few] Wklejono efekt do { $count } linijek
       *[other] Wklejono efekt do { $count } linijek
    }

hss-effect-not-pasted = Nie wklejono efektu

hss-effect-replaced =
    { $count ->
        [one] Zastąpiono istniejący efekt w { $count } linijce.
        [few] Zastąpiono istniejące efekty w { $count } linijkach.
       *[other] Zastąpiono istniejące efekty w { $count } linijkach.
    }

hss-effect-outside-track =
    { $count ->
        [one] Dane ruchu nie obejmują { $count } linijki.
        [few] Dane ruchu nie obejmują { $count } linijek.
       *[other] Dane ruchu nie obejmują { $count } linijek.
    }

hss-effect-unfit =
    { $count ->
        [one] Pominięto { $count } niepasującą linijkę (efekty dotyczą zwykłych linijek; szablony — karaoke).
        [few] Pominięto { $count } niepasujące linijki (efekty dotyczą zwykłych linijek; szablony — karaoke).
       *[other] Pominięto { $count } niepasujących linijek (efekty dotyczą zwykłych linijek; szablony — karaoke).
    }

hss-effect-is-there = Te linijki mają już ten efekt.
