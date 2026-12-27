layers-turn-on-glow-border-or = Włącz poświatę, obwódkę lub cień.

layers-select-the-lines-to-build = Zaznacz linijki, pod którymi mają powstać warstwy.

layers-at-most-glow-layer-s =
    { $count ->
        [one] Naraz można zbudować najwyżej { $count } warstwę poświaty.
        [few] Naraz można zbudować najwyżej { $count } warstwy poświaty.
       *[other] Naraz można zbudować najwyżej { $count } warstw poświaty.
    }

layers-a-shadow-can-have-at =
    { $count ->
        [one] Cień obsługuje najwyżej { $count } krok. Wybierz mniej kroków.
        [few] Cień obsługuje najwyżej { $count } kroki. Wybierz mniej kroków.
       *[other] Cień obsługuje najwyżej { $count } kroków. Wybierz mniej kroków.
    }

layers-that-builds-more-than-line =
    { $count ->
        [one] To utworzy ponad { $count } linijkę. Zaznacz mniej linijek.
        [few] To utworzy ponad { $count } linijki. Zaznacz mniej linijek.
       *[other] To utworzy ponad { $count } linijek. Zaznacz mniej linijek.
    }

layers-nothing-to-build-for-the = Dla zaznaczonych linijek nie ma czego budować.

layers-builds-line-s-under-line =
    { $count ->
        [one] Buduje { $count } linijkę pod linijką { $arg1 }.
        [few] Buduje { $count } linijki pod linijką { $arg1 }.
       *[other] Buduje { $count } linijek pod linijką { $arg1 }.
    }

layers-it-moves-up-from-layer = Przesuwa się w górę z warstwy { $arg1 } na warstwę { $arg2 }.

layers-builds-line-s-under-the =
    { $count ->
        [one] Buduje { $count } linijkę pod zaznaczonymi linijkami.
        [few] Buduje { $count } linijki pod zaznaczonymi linijkami.
       *[other] Buduje { $count } linijek pod zaznaczonymi linijkami.
    }

layers-each-moves-up-by-the = Każda przesuwa się w górę o liczbę warstw zbudowanych pod nią.

layers-line-s-have-no-border =
    { $count ->
        [one] { $count } linijka nie ma obwódki i pomija Obwódkę.
        [few] { $count } linijki nie mają obwódki i pomijają Obwódkę.
       *[other] { $count } linijek nie ma obwódki i pomija Obwódkę.
    }

layers-line-s-have-a-shadow =
    { $count ->
        [one] { $count } linijka ma cień poniżej 1 px i pomija Cień.
        [few] { $count } linijki mają cień poniżej 1 px i pomijają Cień.
       *[other] { $count } linijek ma cień poniżej 1 px i pomija Cień.
    }

layers-line-layer-is-shown-with = Linijka { $arg1 } (warstwa { $arg2 }) nakłada się na linijkę { $arg3 } i była nad nią. Zbudowanie warstw pod linijką { $arg3 } ją zasłoni.

layers-the-layers-can-t-be = Nie można tutaj zbudować warstw.

layers-build-layers-once-from-blur = Uruchom najpierw „Warstwy rozmycia i poświaty…”, aby ustawić wartości.

layers-built-layer-line-s =
    { $count ->
        [one] Zbudowano { $count } linijkę warstw
        [few] Zbudowano { $count } linijki warstw
       *[other] Zbudowano { $count } linijek warstw
    }

layers-blur-and-glow-layers = Warstwy rozmycia i poświaty

layers-line = Linijka

layers-glow = Poświata

layers-blurred-copies-under-each-line = Rozmyte kopie pod każdą linijką

layers-blur = Rozmycie

layers-border = Obwódka

layers-colour = Kolor

layers-alpha = Alfa

layers-glow-blur = Rozmycie poświaty { $arg1 }

layers-glow-border-added-to-the = Obwódka poświaty { $arg1 } (dodawana do obwódki linijki)

layers-glow-colour-the-line-s = Kolor poświaty { $arg1 } (używa koloru obwódki linijki)

layers-glow-colour = Kolor poświaty { $arg1 }

layers-glow-alpha-hex = Alfa poświaty { $arg1 } (hex)

layers-remove-glow = Usuń poświatę { $arg1 }

layers-add-a-glow-layer = Dodaj warstwę poświaty

layers-the-border-on-its-own = Osobna warstwa obwódki, rozmywana niezależnie od wypełnienia

layers-under-the-border = Pod obwódką

layers-border-colour = Kolor obwódki

layers-transparent = Przezroczyste

layers-a-thin-fill-coloured-border = Cienka obwódka w kolorze wypełnienia zamykająca szczelinę pod rozmyciem

layers-border-blur = Rozmycie obwódki

layers-line-s = Z linijki

layers-the-fill-keeps-the-line = Wypełnienie zachowuje rozmycie linijki.

layers-hide-the-fill-under-the = Ukryj wypełnienie pod obwódką podczas zanikania

layers-fade-transition-ms = Przejście zanikania (ms)

layers-ms = ms

layers-second-border = Druga obwódka

layers-second-border-width = Grubość drugiej obwódki

layers-second-border-colour-the-line = Kolor drugiej obwódki (używa koloru wypełnienia linijki)

layers-second-border-colour = Kolor drugiej obwódki

layers-shadow = Cień

layers-a-3d-shadow-of-stacked = Cień 3D z nałożonych kopii

layers-steps = Kroki

layers-auto = Automatycznie

layers-auto-one-a-pixel-of = Automatycznie: jeden krok na każdy piksel przesunięcia cienia linijki

layers-nearest-copy-the-line-s = Kolor najbliższej kopii (używa koloru cienia linijki)

layers-nearest-copy-colour = Kolor najbliższej kopii

layers-farthest-copy-the-line-s = Kolor najdalszej kopii (używa koloru cienia linijki)

layers-farthest-copy-colour = Kolor najdalszej kopii

layers-nearest-copy-alpha-hex = Alfa najbliższej kopii (hex)

layers-farthest-copy-alpha-hex = Alfa najdalszej kopii (hex)

layers-blur-where-a-line-has = Domyślne rozmycie dla linijek bez rozmycia

layers-preview-on-video = Podgląd na wideo

layers-build-layers = Zbuduj warstwy

layers-cancel = Anuluj
