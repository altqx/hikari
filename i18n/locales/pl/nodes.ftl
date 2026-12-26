nodes-for-each = Dla każdego

nodes-repeat = Powtórz

nodes-each-unit-count-times-j = Każda jednostka `count` razy; j przebiega od 1 do count.

nodes-frames = Klatki

nodes-unit-info = Informacje o jednostce

nodes-each-unit-of-every-karaoke = Każda jednostka każdej linijki karaoke, do której stosowany jest graf: sama linijka, jej sylaby, ich znaki albo furigana. Puste jednostki (bez czasu trwania lub złożone z samych spacji) można pominąć.

nodes-each-unit-once-per-step = Każda jednostka raz na krok czasowy od `start` do `end` (bezwzględne ms); bez nich używany jest własny zakres jednostki.

nodes-number = Liczba

nodes-a-number = Liczba.

nodes-text = Tekst

nodes-a-text = Ciąg tekstowy.

nodes-colour = Kolor

nodes-a-colour = Kolor.

nodes-point = Punkt

nodes-a-point-from-its-coordinates = Punkt z jego współrzędnych.

nodes-choose = Wybierz

nodes-one-of-a-list-of = Wybiera wartość z listy według indeksu od 1 (zawija po końcu listy).

nodes-calculate = Oblicz

nodes-compare = Porównaj

nodes-whether-a-stands-in-that = Sprawdza, czy a i b spełniają wybrane porównanie.

nodes-progress = Postęp

nodes-how-far-index-is-through = Znormalizowana pozycja indeksu w obrębie count (od 0 do 1), z opcjonalnym złagodzeniem.

nodes-random = Losowa

nodes-a-seeded-random-number-from = Pseudolosowa liczba z ziarna od min do max, w wielokrotnościach step od min, gdy step > 0. To samo ziarno grafu, węzeł i zakres dają tę samą liczbę przy każdym uruchomieniu i na każdej platformie.

nodes-retime = Zmień timing

nodes-a-line-s-start-and = Oblicza czas początkowy i końcowy jak retime(mode, start_offset, end_offset) w templaterze.

nodes-several-tags = Wiele tagów

nodes-move-after-before-with-its = \move po `before`, z czasami po włączeniu timingu; albo przesuwa fragmenty przez ich cień wewnątrz węzła Zbuduj.

nodes-how-loud-the-audio-is = Mierzy głośność audio w jednostce (lub od Start do End w ms). Level to amplituda szczytowa (od 0 do 1); Low i High to minimalna i maksymalna próbka (od −1 do 1). Zwraca 0 bez audio.

nodes-the-units-of-the-current = Łączy jednostki bieżącej linijki w jedną linijkę: tagi każdej jednostki, a po nich jej tekst (domyślnie własny tekst jednostki).

nodes-one-line-per-unit-the = Jedna linijka na jednostkę: linijka źródłowa z tymi czasami, warstwą, tagami i tekstem (lub rysunkiem), Efekt „fx <nazwa grafu>”. Niepodłączone czasy pochodzą z linijki źródłowej. Kolejność jak w templaterze: najpierw jednostki linijki, potem według sylaby, potem według `order`.

nodes-a-graph-inside-a-node = Graf wewnątrz węzła. Jego wejścia to porty Wejścia grupy, a wyjścia to porty Wyjścia grupy.

nodes-lua-code-run-in-the = Uruchamia kod Lua w procesie pomocniczym automatyzacji raz na linijkę (wymaga zaufania kodowi Lua dokumentu). Odczytuje wejścia jako zmienne globalne i zapisuje wyjścia do zmiennych globalnych; liczby losowe nie są udostępniane.

nodes-the-first-step-s-start = Początek pierwszego kroku (null używa początku jednostki).

nodes-the-last-step-s-end = Koniec ostatniego kroku (null używa końca jednostki).

nodes-the-values-type = Typ wartości.

nodes-added-to-the-graph-s-51f1fea7 = Dodawane do ziarna grafu.

nodes-the-templater-s-retime-mode = Tryb retime templatera.

nodes-when-it-starts-from-the = Kiedy się zaczyna, od początku linijki.

nodes-the-unit-s-text-while-6ff94710 = Zapasowy tekst jednostki bez połączenia: zwykły, z tagami lub brak.

nodes-write-the-line = Zapisuje linijkę.

nodes-its-layer = Jej warstwa.

nodes-the-unit-s-text-while-6fd78121 = Zapasowy tekst jednostki bez podłączonego tekstu lub rysunku: zwykły, z tagami lub brak.

nodes-stagger = Przesunięcie schodkowe

nodes-clip-gradient = Gradient wycinka

nodes-each-unit-once-per-strip = Każda jednostka raz na pasek jej prostokąta, obok siebie w poziomie lub piętrowo w pionie: prostokąt \clip paska (całe piksele, wspólne krawędzie) i jego kolor wzdłuż gradientu.

nodes-array = Szyk

nodes-each-unit-once-per-copy = Powtarza każdą jednostkę na siatce, okręgu lub równomiernie wzdłuż ścieżki od jej pozycji. Kąt w stopniach (tak jak \frz).

nodes-particles = Cząsteczki

nodes-each-unit-once-per-particle = Rozrzuca losowo kopie każdej jednostki na prostokącie lub elipsie wyśrodkowanej na niej. Deterministyczne między uruchomieniami i platformami dla danego ziarna i linijki.

nodes-highlights = Podświetlenia

nodes-each-syllable-or-character-once = Każda sylaba lub znak raz na podświetlenie, jak modyfikator multi w templaterze: początek, koniec i czas trwania podświetlenia. Furigana lub jednostka linijki ma jedno, własne.

nodes-inline-fx = Inline-fx

nodes-only-the-units-whose-inline = Tylko jednostki, których inline-fx ({"{"}\-name{"}"}, zachowywane do następnego) jest równe `fx`, jak modyfikator fx w templaterze. Znaki dziedziczą je po sylabie; jednostka linijki nie ma żadnego.

nodes-what-the-karaoke-templater-s = Wartości zmiennych $variables templatera karaoke dla bieżącej jednostki i jej linijki, zaokrąglone tak jak w templaterze. Czasy sylaby liczone są od początku linijki. line_alignment to pierwszy tag \an linijki lub wyrównanie jej stylu.

nodes-source-tags = Tagi źródłowe

nodes-the-unit-s-values-from = Wartości jednostki z tagów linijki źródłowej z domyślnym pobraniem ze stylu.

nodes-works-out-a-number-from = Oblicza liczbę z wejść przy użyciu wybranej operacji.

nodes-step-times-the-place-index = step pomnożone przez miejsce: index - 1 od początku, count - index od końca lub odległość od środka.

nodes-tag = Tag

nodes-one-override-tag-after-before = Dopisuje jeden tag po `before`.

nodes-several-override-tags-after-before = Dopisuje wiele tagów po Before w kolejności. Każdy wiersz może mieć stałą wartość lub udostępniać port wejściowy.

nodes-move = Ruch

nodes-fade = Zanikanie

nodes-fad-after-before = \fad po `before`.

nodes-transform = Przekształcenie

nodes-t-over-tags-after-before = Dopisuje \t na `tags` po `before` (zawiera t1 i t2 po włączeniu timingu oraz accel, gdy różne od 1).

nodes-gradient = Gradient

nodes-the-colour-at-progress-0 = Kolor w punkcie postępu (od 0 do 1) wzdłuż równomiernie rozłożonych przystanków.

nodes-audio-peaks = Szczyty audio

nodes-shape = Kształt

nodes-a-vector-drawing = Rysunek wektorowy.

nodes-join = Połącz

nodes-build = Zbuduj

nodes-gathers-pieces-into-one-line = Zbiera fragmenty w jedną linijkę, od najwcześniejszego początku do najpóźniejszego końca fragmentu. Niepodłączony tekst fragmentu używa tekstu jednostki węzła Emituj.

nodes-emit = Emituj

nodes-group = Grupa

nodes-group-input = Wejście grupy

nodes-inside-a-group-its-inputs = Udostępnia wejścia grupy wewnątrz grupy.

nodes-group-output = Wyjście grupy

nodes-inside-a-group-its-outputs = Zbiera wartości wewnątrz grupy jako jej wyjścia.

nodes-lua = Lua

nodes-what-one-unit-is = Czym jest jedna jednostka.

nodes-leave-out-units-with-no = Pomija jednostki o zerowym czasie trwania lub zawierające tylko białe znaki.

nodes-keep-the-source-line-s = Zachowuje pierwszy blok tagów linijki źródłowej i tagi śródliniowe każdej jednostki; przy konflikcie wygrywają tagi grafu.

nodes-how-many-times = Ile razy.

nodes-one-step-in-ms = Jeden krok, w ms.

nodes-how-many-strips = Liczba pasków.

nodes-strips-side-by-side-from = Paski obok siebie od lewej do prawej lub ułożone od góry do dołu.

nodes-the-gradient-s-stops-as = Przystanki gradientu jako #RRGGBB, co najmniej jeden.

nodes-added-to-the-box-on = Dodawane do prostokąta z każdej strony, w pikselach.

nodes-where-the-copies-go = Gdzie trafiają kopie.

nodes-grid-copies-in-a-row = Siatka: liczba kopii w wierszu.

nodes-grid-rows = Siatka: liczba wierszy.

nodes-grid-from-one-copy-to = Siatka: odstęp od jednej kopii do kolejnej jako [poziomo, pionowo].

nodes-circle-and-path-how-many = Okrąg i ścieżka: liczba kopii.

nodes-circle-its-radius = Okrąg: promień.

nodes-circle-the-first-copy-s = Okrąg: kąt pierwszej kopii, w stopniach przeciwnie do ruchu wskazówek zegara od prawej.

nodes-rotate-and-scale-the-copies = Obraca i skaluje przesunięcia kopii wokół pozycji jednostki.

nodes-degrees-counter-clockwise-to-rotate-2453e857 = Stopnie przeciwnie do ruchu wskazówek zegara, o jakie obrócić przesunięcia i dodać do kąta.

nodes-scale-the-offsets-in-percent = Skaluje przesunięcia w procentach.

nodes-how-many-particles = Liczba cząsteczek.

nodes-the-area-they-spread-over = Obszar, na którym się rozpraszają.

nodes-the-area-s-width = Szerokość obszaru.

nodes-the-area-s-height = Wysokość obszaru.

nodes-one-layout-for-the-whole = Jeden układ na całe uruchomienie, na linijkę, na jednostkę (taki sam w powtórzeniach i klatkach) albo na fragment.

nodes-the-span-s-start-null = Początek zakresu (null używa początku jednostki).

nodes-the-span-s-end-null = Koniec zakresu (null używa końca jednostki).

nodes-the-window-in-ms-the = Okno uśredniania w ms (0 wyłącza wygładzanie).

nodes-whether-to-read-the-whole = Czy odczytać cały zakres, czy chwilę w nim.

nodes-leave-out-highlights-with-no = Pomija podświetlenia o zerowym czasie trwania.

nodes-the-inline-fx-name-empty = Nazwa inline-fx do dopasowania (puste dopasowuje jednostki bez niego).

nodes-the-number = Liczba.

nodes-the-text = Tekst.

nodes-the-colour-as-rrggbb = Kolor jako #RRGGBB.

nodes-across = Poziomo.

nodes-down = Pionowo.

nodes-the-values-at-least-one = Wartości, co najmniej jedna.

nodes-the-place = Miejsce.

nodes-the-operation = Operacja.

nodes-the-first-operand = Pierwszy argument.

nodes-the-second-operand = Drugi argument.

nodes-the-third-operand = Trzeci argument.

nodes-the-fourth-operand = Czwarty argument.

nodes-the-fifth-operand = Piąty argument.

nodes-the-first-point = Pierwszy punkt.

nodes-the-second-point = Drugi punkt.

nodes-the-easing-quadratic-for-ease = Złagodzenie (kwadratowe), dla operacji ease.

nodes-the-relation = Relacja.

nodes-the-easing-quadratic = Złagodzenie (kwadratowe).

nodes-the-place-from-1 = Miejsce, liczone od 1.

nodes-how-many-places = Liczba miejsc.

nodes-the-smallest-value = Najmniejsza wartość.

nodes-the-largest-value = Największa wartość.

nodes-0-any-value = Rozmiar kroku (0 pozwala na dowolną wartość).

nodes-one-number-for-the-whole = Jedna liczba na całe uruchomienie, na linijkę, na jednostkę (taka sama w powtórzeniach i klatkach) albo na fragment.

nodes-added-to-the-start-sylpct = Dodawane do początku (sylpct: procent).

nodes-added-to-the-end-sylpct = Dodawane do końca (sylpct: procent).

nodes-where-the-first-unit-is = Gdzie znajduje się pierwsza jednostka.

nodes-the-time-between-places = Czas między miejscami.

nodes-the-tag-without-its-backslash = Nazwa tagu bez początkowego ukośnika odwrotnego.

nodes-its-number = Jego liczba.

nodes-its-point-as-x-y = Jego punkt jako [x, y].

nodes-its-second-point = Jego drugi punkt.

nodes-its-colour-as-rrggbb = Jego kolor jako #RRGGBB.

nodes-its-alpha-0-opaque-to = Jego alfa, od 0 (nieprzezroczyste) do 255.

nodes-its-text = Jego tekst.

nodes-vector-drawing-commands-for-clip = Polecenia rysunku wektorowego dla clip lub iclip.

nodes-seven-fade-values-a1-a2 = Siedem wartości zanikania: a1, a2, a3 (od 0 do 255) oraz t1, t2, t3, t4 (ms).

nodes-the-tag-rows-each-a = Wiersze tagów: każdy zawiera tag, wartość i opcjonalną flagę wejścia.

nodes-where-it-starts-as-x = Punkt początkowy jako [x, y].

nodes-where-it-ends = Punkt końcowy.

nodes-write-t1-and-t2 = Zapisz t1 i t2.

nodes-when-it-ends = Kiedy się kończy.

nodes-read-from-and-to-as = Traktuje from i to jako przesunięcia od pozycji jednostki, obrócone i przeskalowane.

nodes-degrees-counter-clockwise-to-rotate-e203cccf = Stopnie przeciwnie do ruchu wskazówek zegara, o jakie obrócić przesunięcia.

nodes-move-the-whole-line-with = Przesuwa całą linijkę za pomocą \move albo każdy fragment wewnątrz Zbuduj przez jego cień.

nodes-points-along-the-path-as = Punkty wzdłuż ścieżki jako x1, y1, x2, y2…

nodes-lua-expression-giving-x-y = Wyrażenie Lua zwracające x, y na podstawie t (od 0 do 1), index, count i u.

nodes-how-steps-share-the-piece = Jak kroki dzielą czas fragmentu: według odległości lub równomiernie.

nodes-the-fade-in-in-ms = Czas pojawiania się w ms.

nodes-the-fade-out-in-ms = Czas znikania w ms.

nodes-the-acceleration = Przyspieszenie.

nodes-the-stops-as-rrggbb-at = Przystanki jako #RRGGBB, co najmniej jeden.

nodes-how-far-along = Jak daleko wzdłuż gradientu.

nodes-the-drawing-commands = Polecenia rysunku.

nodes-the-p-scale = Skala \p.

nodes-what-one-built-line-holds = Co zawiera jedna zbudowana linijka: wszystkie fragmenty z linijki źródłowej czy fragmenty jednej jednostki.

nodes-what-each-piece-means-for = Co oznacza „Każdy fragment” dla węzłów Losowa i Cząsteczki w tym węźle Zbuduj.

nodes-added-to-the-graph-s-3e1738af = Dodawane do ziarna grafu dla węzłów pod tym węzłem Zbuduj.

nodes-its-place-among-the-emits = Miejsce wśród węzłów Emituj dla jednej jednostki; remisy zachowują kolejność w grafie.

nodes-the-inner-nodes-and-wires = Wewnętrzne węzły i połączenia.

nodes-the-ports-each-a-name = Porty: każdy ma nazwę i typ portu.

nodes-its-inputs-each-a-name = Jego wejścia: każde ma nazwę i typ portu.

# A line under the Calculate node's operation in the Node panel, on what the operation "add" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-plus-b = A plus B.

# A line under the Calculate node's operation in the Node panel, on what the operation "subtract" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-minus-b = A minus B.

# A line under the Calculate node's operation in the Node panel, on what the operation "multiply" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-times-b = A razy B.

# A line under the Calculate node's operation in the Node panel, on what the operation "divide" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-divided-by-b = A dzielone przez B.

# A line under the Calculate node's operation in the Node panel, on what the operation "modulo" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-what-is-left-of-a = Reszta z dzielenia A przez B.

# A line under the Calculate node's operation in the Node panel, on what the operation "power" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-to-the-power-of = A do potęgi B.

# A line under the Calculate node's operation in the Node panel, on what the operation "minimum" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-smaller-of-a-and = Mniejsza z liczb A i B.

# A line under the Calculate node's operation in the Node panel, on what the operation "maximum" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-larger-of-a-and = Większa z liczb A i B.

# A line under the Calculate node's operation in the Node panel, on what the operation "floor" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-a-down-to-a = Zaokrągla A w dół do liczby całkowitej.

# A line under the Calculate node's operation in the Node panel, on what the operation "ceil" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-a-up-to-a = Zaokrągla A w górę do liczby całkowitej.

# A line under the Calculate node's operation in the Node panel, on what the operation "round" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-a-to-the-nearest = Zaokrągla A do najbliższej liczby całkowitej; połówki w górę.

# A line under the Calculate node's operation in the Node panel, on what the operation "absolute" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-without-its-sign = A bez znaku.

# A line under the Calculate node's operation in the Node panel, on what the operation "negate" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-with-its-sign-flipped = A z odwróconym znakiem.

# A line under the Calculate node's operation in the Node panel, on what the operation "sine" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-sine-of-a-degrees = Sinus A stopni, zaokrąglony do 6 miejsc po przecinku.

# A line under the Calculate node's operation in the Node panel, on what the operation "cosine" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-cosine-of-a-degrees = Cosinus A stopni, zaokrąglony do 6 miejsc po przecinku.

# A line under the Calculate node's operation in the Node panel, on what the operation "clamp" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-keeps-value-between-low-and = Ogranicza Value do przedziału między Low a High.

# A line under the Calculate node's operation in the Node panel, on what the operation "lerp" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-point-t-of-the = Punkt w odległości T od A do B: 0 daje A, 1 daje B.

# A line under the Calculate node's operation in the Node panel, on what the operation "map_range" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-moves-value-from-one-range = Przenosi Value z jednego zakresu w odpowiednie miejsce drugiego.

# A line under the Calculate node's operation in the Node panel, on what the operation "snap" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-value-to-the-nearest = Zaokrągla Value do najbliższej wielokrotności Step.

# A line under the Calculate node's operation in the Node panel, on what the operation "sign" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-1-when-a-is-above = Zwraca 1 dla A dodatniego, −1 dla ujemnego albo 0.

# A line under the Calculate node's operation in the Node panel, on what the operation "fraction" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-part-of-a-after = Część ułamkowa liczby A.

# A line under the Calculate node's operation in the Node panel, on what the operation "square_root" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-square-root-of-a = Pierwiastek kwadratowy z A. Wartości poniżej 0 zwracają 0 i zgłaszają problem.

# A line under the Calculate node's operation in the Node panel, on what the operation "log" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-natural-log-of-a = Logarytm naturalny z A, zaokrąglony do 6 miejsc po przecinku. Wartości 0 lub mniejsze zwracają 0 i zgłaszają problem.

# A line under the Calculate node's operation in the Node panel, on what the operation "exp" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-raises-e-to-the-power = Podnosi e do potęgi A, zaokrąglone do 6 miejsc po przecinku.

# A line under the Calculate node's operation in the Node panel, on what the operation "tangent" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-tangent-of-a-degrees = Tangens A stopni, zaokrąglony do 6 miejsc po przecinku.

# A line under the Calculate node's operation in the Node panel, on what the operation "atan2" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-angle-of-the-point = Kąt punktu (X, Y) w stopniach przeciwnie do ruchu wskazówek zegara od prawej, zaokrąglony do 6 miejsc po przecinku.

# A line under the Calculate node's operation in the Node panel, on what the operation "distance" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-how-far-it-is-from = Odległość od From do To.

# A line under the Calculate node's operation in the Node panel, on what the operation "angle" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-direction-from-from-to = Kierunek od From do To w stopniach, zgodnie z obrotem \frz: w górę i w prawo to 45.

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_sine" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rises-smoothly-from-low-to = Rośnie płynnie od Low do High i z powrotem, gdy Phase przechodzi od 0 do 1, a potem się powtarza.

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_triangle" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rises-straight-from-low-to-e663593c = Rośnie liniowo od Low do High i z powrotem, gdy Phase przechodzi od 0 do 1, a potem się powtarza.

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_square" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-low-for-the-first-half = Low w pierwszej połowie, gdy Phase przechodzi od 0 do 1, High w drugiej, a potem się powtarza.

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_saw" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rises-straight-from-low-to-71f1ecad = Rośnie liniowo od Low do High, gdy Phase przechodzi od 0 do 1, po czym wraca skokowo do Low.

# A line under the Calculate node's operation in the Node panel, on what the operation "ease" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-keeps-t-between-0-and = Ogranicza T do przedziału od 0 do 1, a następnie łagodzi je krzywą.

# A Random node's scope choice in the Node panel: one value for the whole graph run
# ----------
# A Particles node's scope choice in the Node panel: one layout for the whole graph run
# ----------
# A Build node's scope choice in the Node panel: one value for the whole graph run
nodes-the-graph-s-seed = Ziarno grafu

# A Random node's scope choice in the Node panel: one value per subtitle line
# ----------
# A Particles node's scope choice in the Node panel: one layout per subtitle line
# ----------
# A Build node's scope choice in the Node panel: one value per built line
nodes-each-line = Każda linijka

# A Random node's scope choice in the Node panel: one value per unit (syllable, character or furigana)
# ----------
# A Particles node's scope choice in the Node panel: one layout per unit (syllable, character or furigana)
# ----------
# A Build node's scope choice in the Node panel: one value per unit (syllable, character or furigana)
nodes-each-unit = Każda jednostka

# A Random node's scope choice in the Node panel: one value per generated piece
# ----------
# A Particles node's scope choice in the Node panel: one layout per generated piece
# ----------
# A Build node's scope choice in the Node panel: one value per generated piece
nodes-each-piece = Każdy fragment

# An Audio peaks anchor choice in the Node panel: read across the whole span
nodes-span = Zakres

# An Audio peaks anchor choice in the Node panel: read around the span's start
nodes-start = Początek

# An Audio peaks anchor choice in the Node panel: read around the span's midpoint
nodes-middle = Środek

# An Audio peaks anchor choice in the Node panel: read around the span's end
nodes-end = Koniec

nodes-the-code = Kod.

nodes-its-outputs = Jego wyjścia.

nodes-units = Jednostki

nodes-values = Wartości

nodes-math = Matematyka

nodes-time = Czas

nodes-tags = Tagi

nodes-colours = Kolory

nodes-audio = Audio

nodes-drawings = Rysunki

nodes-output = Wyjście

nodes-groups = Grupy

nodes-text-to-drawing = Tekst na rysunek

nodes-the-text-unwired-the-unit = Tekst (bez połączenia — własny tekst jednostki) narysowany czcionką stylu linijki w skali \p1 od lewego górnego rogu tekstu, tak jak rysuje text_to_shape z Yutils. width i height to wymiary tekstu.

nodes-combine-drawings = Połącz rysunki

nodes-a-and-b-combined-each = Łączy rysunki a i b (suma, różnica a minus b, część wspólna lub różnica symetryczna). Zachowuje skalę \p każdego wejścia i zwraca wynik w \p1.

nodes-how-to-combine-them = Sposób ich połączenia.

nodes-group-arithmetic = Arytmetyka
nodes-group-rounding = Zaokrąglanie
nodes-group-comparison = Porównania
nodes-group-waves-trig = Fale i trygonometria
nodes-group-curves-mapping = Krzywe i mapowanie
nodes-group-points = Punkty
nodes-group-retime-line = Linijka
nodes-group-retime-syl = Sylaba
nodes-group-retime-absolute = Bezwzględne
nodes-group-tag-position = Pozycja i układ
nodes-group-tag-colour = Kolor i alfa
nodes-group-tag-border = Obwódka i cień
nodes-group-tag-font = Czcionka i skala
nodes-group-tag-transform = Przekształcenie i wycinek
nodes-group-tag-karaoke = Karaoke

nodes-choice-precision-auto = Automatycznie (wg tagu)
nodes-choice-precision-0 = Liczby całkowite (0)
nodes-choice-precision-1 = 1 miejsce po przecinku
nodes-choice-precision-2 = 2 miejsca po przecinku
nodes-choice-precision-3 = 3 miejsca po przecinku
nodes-choice-precision-4 = 4 miejsca po przecinku
nodes-choice-precision-5 = 5 miejsc po przecinku
nodes-choice-precision-6 = 6 miejsc po przecinku

nodes-choice-unit-syl = Sylaba
nodes-choice-unit-line = Linijka
nodes-choice-unit-char = Znak
nodes-choice-unit-furi = Furigana
nodes-choice-direction-across = W poprzek (od lewej do prawej)
nodes-choice-direction-down = W dół (od góry do dołu)
nodes-choice-shape-grid = Siatka
nodes-choice-shape-circle = Okrąg
nodes-choice-shape-path = Ścieżka
nodes-choice-area-rectangle = Prostokąt
nodes-choice-area-ellipse = Elipsa
nodes-choice-noise-gradient = Szum gradientowy
nodes-choice-noise-value = Szum wartościowy
nodes-choice-space-screen = Ekran
nodes-choice-space-unit = Jednostka
nodes-choice-pattern-stripes = Paski
nodes-choice-pattern-checkers = Szachownica
nodes-choice-pattern-rings = Pierścienie
nodes-choice-pattern-linear = Gradient liniowy
nodes-choice-pattern-radial = Gradient promienisty
nodes-choice-region-line = Ramka linijki
nodes-choice-region-unit = Ramka jednostki
nodes-choice-region-frame = Cała klatka
nodes-choice-trace-smooth = Gładki
nodes-choice-trace-blocky = Kanciasty
nodes-choice-layers-stacked = Nakładane
nodes-choice-layers-banded = Pasmowe
nodes-choice-cells-distance = Odległość do najbliższego punktu
nodes-choice-cells-edge = Krawędzie między komórkami
nodes-choice-cells-cell = Jedna wartość na komórkę
nodes-choice-mix-mix = Mieszaj
nodes-choice-mix-add = Dodaj
nodes-choice-mix-multiply = Pomnóż
nodes-choice-mix-minimum = Minimum
nodes-choice-mix-maximum = Maksimum
nodes-choice-image-luma = Luminancja
nodes-choice-image-alpha = Alfa
nodes-choice-image-red = Czerwony
nodes-choice-image-green = Zielony
nodes-choice-image-blue = Niebieski
nodes-choice-image-once = Raz
nodes-choice-image-tile = Kafelkuj
nodes-choice-type-number = Liczba
nodes-choice-type-text = Tekst
nodes-choice-type-colour = Kolor
nodes-choice-type-alpha = Alfa
nodes-choice-type-time = Czas
nodes-choice-ease-linear = Liniowe
nodes-choice-ease-in = Łagodne wejście
nodes-choice-ease-out = Łagodne wyjście
nodes-choice-ease-in-out = Łagodne wejście i wyjście
nodes-choice-cmp-less = Mniejsze niż (<)
nodes-choice-cmp-less-or-equal = Mniejsze lub równe (≤)
nodes-choice-cmp-equal = Równe (=)
nodes-choice-cmp-not-equal = Różne (≠)
nodes-choice-cmp-greater-or-equal = Większe lub równe (≥)
nodes-choice-cmp-greater = Większe niż (>)
nodes-choice-calc-add = Dodaj (+)
nodes-choice-calc-subtract = Odejmij (−)
nodes-choice-calc-multiply = Pomnóż (×)
nodes-choice-calc-divide = Podziel (÷)
nodes-choice-calc-modulo = Reszta z dzielenia
nodes-choice-calc-power = Potęga
nodes-choice-calc-square-root = Pierwiastek kwadratowy
nodes-choice-calc-log = Logarytm naturalny
nodes-choice-calc-exp = Funkcja wykładnicza
nodes-choice-calc-absolute = Wartość bezwzględna
nodes-choice-calc-negate = Zmień znak
nodes-choice-calc-sign = Znak liczby
nodes-choice-calc-floor = Podłoga
nodes-choice-calc-ceil = Sufit
nodes-choice-calc-round = Zaokrąglij
nodes-choice-calc-fraction = Część ułamkowa
nodes-choice-calc-snap = Przyklej do kroku
nodes-choice-calc-minimum = Minimum
nodes-choice-calc-maximum = Maksimum
nodes-choice-calc-clamp = Ogranicz
nodes-choice-calc-sine = Sinus
nodes-choice-calc-cosine = Cosinus
nodes-choice-calc-tangent = Tangens
nodes-choice-calc-atan2 = Kąt (atan2)
nodes-choice-calc-wave-sine = Fala sinusoidalna
nodes-choice-calc-wave-triangle = Fala trójkątna
nodes-choice-calc-wave-square = Fala prostokątna
nodes-choice-calc-wave-saw = Fala piłokształtna
nodes-choice-calc-lerp = Interpolacja liniowa
nodes-choice-calc-map-range = Mapuj zakres
nodes-choice-calc-ease = Złagodź
nodes-choice-calc-distance = Odległość między punktami
nodes-choice-calc-angle = Kąt między punktami
nodes-choice-retime-line = Cała linijka
nodes-choice-retime-preline = Przed linijką
nodes-choice-retime-postline = Po linijce
nodes-choice-retime-syl = Sylaba
nodes-choice-retime-presyl = Przed sylabą
nodes-choice-retime-postsyl = Po sylabie
nodes-choice-retime-start2syl = Od początku linijki do sylaby
nodes-choice-retime-syl2end = Od sylaby do końca linijki
nodes-choice-retime-sylpct = Procent sylaby
nodes-choice-retime-set = Ustaw początek i koniec
nodes-choice-stagger-centre = Środek
nodes-choice-move-line = Linijka (\move)
nodes-choice-move-pieces = Fragmenty (ścieżka cienia)
nodes-choice-timing-by-length = Według odległości
nodes-choice-timing-even = Równe kroki
nodes-choice-combine-unite = Suma
nodes-choice-combine-subtract = Różnica
nodes-choice-combine-intersect = Część wspólna
nodes-choice-combine-exclude = Różnica symetryczna
nodes-choice-unit-text-stripped = Zwykły tekst
nodes-choice-unit-text-raw = Oryginalny tekst z tagami
nodes-choice-unit-text-none = Bez tekstu
nodes-choice-tag-an = Wyrównanie (\an)
nodes-choice-tag-a = Starsze wyrównanie (\a)
nodes-choice-tag-pos = Pozycja (\pos)
nodes-choice-tag-org = Środek obrotu (\org)
nodes-choice-tag-q = Styl łamania wiersza (\q)
nodes-choice-tag-pbo = Przesunięcie bazowe rysunku (\pbo)
nodes-choice-tag-c = Kolor podstawowy (\c)
nodes-choice-tag-1c = Kolor podstawowy (\1c)
nodes-choice-tag-2c = Kolor zastępczy (\2c)
nodes-choice-tag-3c = Kolor obwódki (\3c)
nodes-choice-tag-4c = Kolor cienia (\4c)
nodes-choice-tag-alpha = Ogólna alfa (\alpha)
nodes-choice-tag-1a = Alfa koloru podstawowego (\1a)
nodes-choice-tag-2a = Alfa koloru zastępczego (\2a)
nodes-choice-tag-3a = Alfa obwódki (\3a)
nodes-choice-tag-4a = Alfa cienia (\4a)
nodes-choice-tag-fade = Złożone zanikanie (\fade)
nodes-choice-tag-bord = Obwódka (\bord)
nodes-choice-tag-xbord = Obwódka pozioma (\xbord)
nodes-choice-tag-ybord = Obwódka pionowa (\ybord)
nodes-choice-tag-shad = Głębokość cienia (\shad)
nodes-choice-tag-xshad = Cień poziomy (\xshad)
nodes-choice-tag-yshad = Cień pionowy (\yshad)
nodes-choice-tag-be = Rozmycie krawędzi (\be)
nodes-choice-tag-blur = Rozmycie Gaussa (\blur)
nodes-choice-tag-fn = Nazwa czcionki (\fn)
nodes-choice-tag-fs = Rozmiar czcionki (\fs)
nodes-choice-tag-fscx = Skala pozioma (\fscx)
nodes-choice-tag-fscy = Skala pionowa (\fscy)
nodes-choice-tag-fsp = Odstęp między znakami (\fsp)
nodes-choice-tag-b = Pogrubienie (\b)
nodes-choice-tag-i = Kursywa (\i)
nodes-choice-tag-u = Podkreślenie (\u)
nodes-choice-tag-s = Przekreślenie (\s)
nodes-choice-tag-fe = Kodowanie czcionki (\fe)
nodes-choice-tag-r = Reset stylu (\r)
nodes-choice-tag-fr = Obrót (\fr)
nodes-choice-tag-frx = Obrót w osi X (\frx)
nodes-choice-tag-fry = Obrót w osi Y (\fry)
nodes-choice-tag-frz = Obrót w osi Z (\frz)
nodes-choice-tag-fax = Pochylenie w osi X (\fax)
nodes-choice-tag-fay = Pochylenie w osi Y (\fay)
nodes-choice-tag-clip = Wycinek (\clip)
nodes-choice-tag-iclip = Odwrócony wycinek (\iclip)
nodes-choice-tag-p = Skala rysunku (\p)
nodes-choice-tag-raw = Surowe tagi
nodes-choice-tag-k = Karaoke (\k)
nodes-choice-tag-kf = Płynne wypełnienie karaoke (\kf)
nodes-choice-tag-ko = Obwódka karaoke (\ko)
nodes-choice-tag-K = Płynne wypełnienie karaoke (\K)
nodes-choice-tag-kt = Czas karaoke (\kt)
nodes-choice-search-placeholder = Szukaj opcji…
nodes-choice-no-matches = Brak pasujących opcji
nodes-field-a = A
nodes-field-accel = Przyspieszenie
nodes-field-alpha = Alfa
nodes-field-amount = Ilość
nodes-field-anchor = Kotwica
nodes-field-angle = Kąt
nodes-field-area = Obszar
nodes-field-b = B
nodes-field-c = C
nodes-field-cell = Komórka
nodes-field-code = Kod
nodes-field-colour = Kolor
nodes-field-colours = Kolory
nodes-field-columns = Kolumny
nodes-field-count = Liczba
nodes-field-d = D
nodes-field-detail = Szczegółowość
nodes-field-direction = Kierunek
nodes-field-drawing = Rysunek
nodes-field-e = E
nodes-field-ease = Złagodzenie
nodes-field-end = Koniec
nodes-field-end-offset = Przesunięcie końca
nodes-field-fade = Zanikanie
nodes-field-fade-in = Pojawianie
nodes-field-fade-out = Znikanie
nodes-field-from = Od
nodes-field-fx = Efekt
nodes-field-height = Wysokość
nodes-field-high = Góra
nodes-field-index = Indeks
nodes-field-invert = Odwróć
nodes-field-jitter = Rozrzut
nodes-field-keep-tags = Zachowaj tagi
nodes-field-kind = Rodzaj
nodes-field-layer = Warstwa
nodes-field-layers = Warstwy
nodes-field-levels = Poziomy
nodes-field-low = Dół
nodes-field-max = Maks.
nodes-field-min = Min.
nodes-field-mode = Tryb
nodes-field-octaves = Oktawy
nodes-field-offset = Przesunięcie
nodes-field-op = Operacja
nodes-field-order = Kolejność
nodes-field-channel = Kanał
nodes-field-file = Plik
nodes-field-repeat = Powtarzanie
nodes-field-output = Wyjście
nodes-field-p = Skala rysunku
nodes-field-padding = Margines
nodes-field-path = Ścieżka
nodes-field-path-expression = Wyrażenie ścieżki
nodes-field-per = Na
nodes-field-period = Okres
nodes-field-point = Punkt
nodes-field-point2 = Drugi punkt
nodes-field-precision = Precyzja
nodes-field-progress = Postęp
nodes-field-q = Styl łamania wiersza
nodes-field-radius = Promień
nodes-field-ratio = Proporcja
nodes-field-region = Obszar
nodes-field-relative = Względne
nodes-field-rotation = Obrót
nodes-field-roughness = Szorstkość
nodes-field-rows = Wiersze
nodes-field-scale = Skala
nodes-field-scope = Zakres
nodes-field-seed = Ziarno
nodes-field-shape = Kształt
nodes-field-size = Rozmiar
nodes-field-skip-blank = Pomiń puste
nodes-field-smoothing = Wygładzanie
nodes-field-space = Przestrzeń
nodes-field-spacing = Odstęp
nodes-field-start = Początek
nodes-field-start-angle = Kąt początkowy
nodes-field-start-offset = Przesunięcie początku
nodes-field-step = Krok
nodes-field-strips = Paski
nodes-field-t1 = Czas początkowy
nodes-field-t2 = Czas końcowy
nodes-field-tag = Tag
nodes-field-tags = Tagi
nodes-field-text = Tekst
nodes-field-threshold = Próg
nodes-field-time = Czas
nodes-field-timed = Z timingiem
nodes-field-timing = Timing
nodes-field-to = Do
nodes-field-tolerance = Tolerancja
nodes-field-type = Typ
nodes-field-unit = Jednostka
nodes-field-unit-text = Tekst jednostki
nodes-field-value = Wartość
nodes-field-values = Wartości
nodes-field-when = Kiedy
nodes-field-width = Szerokość
nodes-field-x = X
nodes-field-y = Y

nodes-decimal-places-for-generated-tag = Miejsca po przecinku dla wygenerowanych liczb w tagach (auto używa wartości domyślnych dla tagu).

nodes-texture-levels = Poziomy tekstury
nodes-each-unit-once-per-level = Każda jednostka raz na poziom tekstury, wektoryzowany w obszarze do rysunków: poziom k obejmuje miejsca, gdzie tekstura osiąga lub przekracza jego próg (nakładane) albo tylko do kolejnego progu (pasmowe). Poziom o zerowym polu nie tworzy jednostki. Rysunki są w pikselach skryptu, dla \an7\pos(0,0).
nodes-how-many-levels = Liczba poziomów.
nodes-the-levels-colours-as-a = Kolory poziomów jako gradient (#RRGGBB), co najmniej jeden.
nodes-what-area-is-traced-the = Wektoryzowany obszar: ramka linijki jednostki, ramka samej jednostki (obie powiększone o margines) albo cała rozdzielczość skryptu.
nodes-added-to-a-line-or = Dodawane do ramki linijki lub jednostki z każdej strony, w pikselach.
nodes-the-sampling-grid-s-step = Krok siatki próbkowania, w pikselach.
nodes-how-far-a-simplified-outline = Jak daleko uproszczony kontur może odejść od oryginału, w pikselach.
nodes-traced-outlines-or-one-rectangle = Wektoryzowane kontury albo jeden prostokąt na ciąg komórek tego samego poziomu.
nodes-each-level-on-top-of = Każdy poziom na poprzednim albo każdy piksel tylko w jednym poziomie.
nodes-the-drawings-p-scale = Skala \p rysunków.
nodes-trace = Wektoryzuj
nodes-where-a-texture-is-at = Miejsca, gdzie tekstura osiąga lub przekracza próg, wektoryzowane w obszarze do jednego rysunku tak jak poziom w Poziomach tekstury: do Połącz rysunki, ścieżki Szyku lub tagu \clip. Rysunki są w pikselach skryptu.
nodes-the-value-from-which-the = Wartość, od której tekstura znajduje się wewnątrz.
nodes-noise = Szum
nodes-seeded-noise-from-0-to = Szum z ziarna od 0 do 1: ulepszony szum gradientowy lub wartościowy, sumowany po oktawach. Czas podany na wejście time przesuwa go wzdłuż trzeciej osi. To samo ziarno grafu, węzeł i zakres dają tę samą teksturę przy każdym uruchomieniu i na każdej platformie.
nodes-where-the-noise-is-along = Położenie szumu wzdłuż trzeciej osi, w ms.
nodes-moves-the-pattern-by-this = Przesuwa wzór o tyle pikseli przed próbkowaniem.
nodes-improved-gradient-noise-or-value = Ulepszony szum gradientowy lub szum wartościowy.
nodes-pixels-per-feature = Piksele na element.
nodes-octaves-summed-1-plain-noise = Liczba sumowanych oktaw (1 dla zwykłego szumu).
nodes-each-octave-s-strength-against = Siła każdej oktawy względem poprzedniej.
nodes-each-octave-s-frequency-against = Częstotliwość każdej oktawy względem poprzedniej.
nodes-the-ms-one-unit-of = Czas w ms na jedną jednostkę ewolucji szumu.
nodes-one-pattern-for-the-whole = Jeden wzór na całe uruchomienie, na linijkę, na jednostkę albo na fragment.
nodes-sample-at-script-pixels-so = Próbkowanie w przestrzeni skryptu (wzór pozostaje nieruchomy) lub jednostki (wzór porusza się z jednostką).
nodes-pattern = Wzór
nodes-an-exact-pattern-from-0 = Dokładny wzór od 0 do 1: paski, szachownica lub pierścienie albo gradient liniowy lub promienisty od `from` (0) do `to` (1).
nodes-the-pattern = Wzór.
nodes-pixels-per-repeat = Piksele na powtórzenie.
nodes-degrees-counter-clockwise = Stopnie przeciwnie do ruchu wskazówek zegara.
nodes-the-share-of-each-repeat = Udział każdego powtórzenia o wartości 1 dla pasków, szachownicy i pierścieni.
nodes-where-a-linear-or-radial-fc616378 = Punkt, gdzie gradient liniowy lub promienisty ma wartość 0, oraz środek pierścieni.
nodes-where-a-linear-or-radial-9360ed86 = Punkt, gdzie gradient liniowy lub promienisty ma wartość 1.
nodes-sample = Próbkuj
nodes-a-texture-s-value-at = Wartość tekstury w punkcie, od 0 do 1.
nodes-where-to-read-the-texture = Miejsce odczytu tekstury, w pikselach skryptu.
nodes-cells = Komórki
nodes-seeded-cell-noise-from-0 = Szum komórkowy z ziarna od 0 do 1: jeden losowo przesunięty punkt na komórkę, zwracający odległość do najbliższego punktu, krawędzie między komórkami (druga najbliższa odległość minus najbliższa) albo stałą wartość dla komórki.
nodes-pixels-per-cell = Piksele na komórkę.
nodes-how-far-each-point-may = Maksymalne przesunięcie od środka komórki (0 daje regularną siatkę).
nodes-the-distance-to-the-nearest = Odległość do najbliższego punktu, krawędzie między komórkami albo jedna wartość na komórkę.
nodes-mix = Mieszaj
nodes-two-textures-combined-point-by = Dwie tekstury połączone punkt po punkcie, ograniczone do 0–1: mieszane według ilości, dodawane, mnożone albo mniejsza bądź większa z dwóch.
nodes-how-much-of-b-0 = Udział b: 0 daje a, 1 daje b.
nodes-adjust = Dostosuj
nodes-a-texture-s-values-with = Przelicza wartości tekstury z zakresu low–high na 0–1, z ograniczeniem i opcjonalnym odwróceniem.
nodes-the-value-that-becomes-0 = Wartość, która staje się 0.
nodes-the-value-that-becomes-1 = Wartość, która staje się 1.
nodes-turn-0-into-1-and = Zamienia 0 na 1 oraz 1 na 0.
nodes-image = Obraz
nodes-an-image-file-beside-the = Próbkuje plik obrazu obok dokumentu (od 0 do 1) do wektoryzacji na rysunki wektorowe. Nie można wyeksportować do linijek szablonu.
nodes-relative-path-to-an-image = Ścieżka względna do pliku obrazu obok dokumentu.
nodes-image-size-as-a-percentage = Rozmiar obrazu jako procent jego pikseli.
nodes-which-channel-of-the-image = Który kanał obrazu próbkować.
nodes-place-the-image-once-or = Umieszcza obraz raz lub kafelkuje go w obu kierunkach.
nodes-textures = Tekstury
