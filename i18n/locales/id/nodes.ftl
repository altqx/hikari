nodes-for-each = Untuk setiap

nodes-repeat = Ulangi

nodes-each-unit-count-times-j = Setiap unit sebanyak `count` kali; j berjalan dari 1 hingga count.

nodes-frames = Bingkai

nodes-unit-info = Info unit

nodes-each-unit-of-every-karaoke = Setiap unit dari tiap baris karaoke yang dikenai grafik: baris itu sendiri, suku katanya, karakternya, atau furigananya. Unit kosong (tanpa durasi atau hanya spasi) dapat dilewati.

nodes-each-unit-once-per-step = Setiap unit sekali per langkah waktu dari `start` hingga `end` (ms absolut); tanpa keduanya, mengikuti rentang unit sendiri.

nodes-number = Angka

nodes-a-number = Sebuah angka.

nodes-text = Teks

nodes-a-text = Sebuah string teks.

nodes-colour = Warna

nodes-a-colour = Sebuah warna.

nodes-point = Titik

nodes-a-point-from-its-coordinates = Sebuah titik dari koordinatnya.

nodes-choose = Pilih

nodes-one-of-a-list-of = Memilih satu nilai dari daftar berdasarkan indeks berbasis 1 (berputar kembali jika melewati akhir).

nodes-calculate = Hitung

nodes-compare = Bandingkan

nodes-whether-a-stands-in-that = Memeriksa apakah a dan b memenuhi perbandingan yang dipilih.

nodes-progress = Progres

nodes-how-far-index-is-through = Posisi ternormalisasi indeks dalam count (0 sampai 1), dengan pelengkungan opsional.

nodes-random = Acak

nodes-a-seeded-random-number-from = Angka acak ber-seed dari min sampai max, dalam kelipatan step dari min jika step di atas 0. Seed grafik, simpul, dan cakupan yang sama menghasilkan angka identik di setiap eksekusi dan platform.

nodes-retime = Atur ulang waktu

nodes-a-line-s-start-and = Menghitung waktu mulai dan selesai seperti retime(mode, start_offset, end_offset) pada pemroses templat.

nodes-several-tags = Beberapa tag

nodes-move-after-before-with-its = \move setelah `before`, beserta waktunya jika berwaktu; atau menggerakkan potongan melalui bayangannya di dalam Build.

nodes-how-loud-the-audio-is = Mengukur kenyaringan audio selama unit (atau dari Start ke End dalam ms). Level adalah amplitudo puncak (0 sampai 1); Low dan High adalah sampel minimum dan maksimum (−1 sampai 1). Mengembalikan 0 tanpa audio.

nodes-the-units-of-the-current = Menggabungkan unit-unit baris saat ini menjadi satu baris: tag ASS tiap unit diikuti teksnya (bawaannya teks unit sendiri).

nodes-one-line-per-unit-the = Satu baris per unit: baris sumber dengan waktu, lapisan, tag, dan teks (atau gambar vektor) ini, Efek "fx <graph name>". Waktu yang tidak terhubung memakai waktu baris sumber. Urutan baris mengikuti pemroses templat: unit Baris dulu, lalu per suku kata, lalu menurut `order`.

nodes-a-graph-inside-a-node = Grafik di dalam sebuah simpul. Masukannya adalah port Group input, keluarannya adalah port Group output.

nodes-lua-code-run-in-the = Menjalankan kode Lua di pembantu otomatisasi sekali per baris (memerlukan kepercayaan Lua dokumen). Membaca masukan sebagai variabel global dan menulis keluaran ke variabel global; angka acak tidak disediakan.

nodes-the-first-step-s-start = Awal langkah pertama (null menggunakan awal unit).

nodes-the-last-step-s-end = Akhir langkah terakhir (null menggunakan akhir unit).

nodes-the-values-type = Tipe nilai.

nodes-added-to-the-graph-s-51f1fea7 = Ditambahkan ke seed grafik.

nodes-the-templater-s-retime-mode = Mode retime pemroses templat.

nodes-when-it-starts-from-the = Kapan dimulai, dihitung dari awal baris.

nodes-the-unit-s-text-while-6ff94710 = Teks cadangan unit saat tidak terhubung: teks biasa, dengan tag, atau tanpa teks.

nodes-write-the-line = Tulis baris.

nodes-its-layer = Lapisannya.

nodes-the-unit-s-text-while-6fd78121 = Teks cadangan unit saat teks atau gambar tidak terhubung: teks biasa, dengan tag, atau tanpa teks.

nodes-stagger = Berjenjang

nodes-clip-gradient = Gradien klip

nodes-each-unit-once-per-strip = Setiap unit sekali per strip kotaknya, berjajar mendatar atau bertumpuk menurun: persegi panjang \clip strip (piksel bulat, berbagi tepi) beserta warnanya di sepanjang gradien.

nodes-array = Susunan

nodes-each-unit-once-per-copy = Mengulang setiap unit membentuk kisi, lingkaran, atau merata sepanjang jalur dari posisinya. Sudut dalam derajat (sama seperti \frz).

nodes-particles = Partikel

nodes-each-unit-once-per-particle = Menyebarkan salinan tiap unit secara acak dalam persegi panjang atau elips yang berpusat padanya. Deterministik di setiap eksekusi dan platform untuk seed dan baris yang sama.

nodes-highlights = Sorotan

nodes-each-syllable-or-character-once = Setiap suku kata atau karakter sekali per sorotan, seperti pengubah multi pada pemroses templat: awal, akhir, dan durasi sorotan. Unit furigana atau baris hanya memiliki satu sorotan miliknya sendiri.

nodes-inline-fx = Inline-fx

nodes-only-the-units-whose-inline = Hanya unit dengan inline-fx ({"{"}\-name{"}"}, berlaku sampai yang berikutnya) bernilai `fx`, seperti pengubah fx pemroses templat. Karakter mengikuti suku katanya; unit baris tidak punya.

nodes-what-the-karaoke-templater-s = Nilai yang diberikan $variables pemroses templat karaoke untuk unit saat ini dan barisnya, dibulatkan dengan cara yang sama. Waktu suku kata dihitung dari awal baris. line_alignment adalah \an pertama baris, atau perataan gayanya.

nodes-source-tags = Tag sumber

nodes-the-unit-s-values-from = Nilai unit dari tag ASS baris sumber, atau kembali ke gayanya jika tidak ada.

nodes-works-out-a-number-from = Menghitung angka dari masukannya menggunakan operasi terpilih.

nodes-step-times-the-place-index = step dikalikan posisi: index - 1 dari awal, count - index dari akhir, atau jarak dari tengah.

nodes-tag = Tag

nodes-one-override-tag-after-before = Menambahkan satu tag ASS setelah `before`.

nodes-several-override-tags-after-before = Menambahkan beberapa tag ASS setelah Before secara berurutan. Setiap baris dapat memakai nilai tetap atau membuka port masukan.

nodes-move = Gerak

nodes-fade = Pudar

nodes-fad-after-before = \fad setelah `before`.

nodes-transform = Transformasi

nodes-t-over-tags-after-before = Menambahkan \t untuk `tags` setelah `before` (menyertakan t1 dan t2 jika berwaktu, serta accel jika bukan 1).

nodes-gradient = Gradien

nodes-the-colour-at-progress-0 = Warna pada progres (0 sampai 1) sepanjang titik henti berjarak merata.

nodes-audio-peaks = Puncak audio

nodes-shape = Bentuk

nodes-a-vector-drawing = Sebuah gambar vektor.

nodes-join = Gabung

nodes-build = Bangun

nodes-gathers-pieces-into-one-line = Mengumpulkan potongan menjadi satu baris, merentang dari awal potongan paling awal hingga akhir potongan paling akhir. Teks potongan yang tidak terhubung memakai teks unit milik Emit.

nodes-emit = Keluarkan

nodes-group = Grup

nodes-group-input = Masukan grup

nodes-inside-a-group-its-inputs = Menampilkan masukan grup di dalam grup.

nodes-group-output = Keluaran grup

nodes-inside-a-group-its-outputs = Mengumpulkan nilai di dalam grup sebagai keluarannya.

nodes-lua = Lua

nodes-what-one-unit-is = Jenis satu unit.

nodes-leave-out-units-with-no = Lewati unit berdurasi nol atau hanya spasi.

nodes-keep-the-source-line-s = Pertahankan blok tag pertama baris sumber dan tag sebaris pada tiap unit; tag grafik menang jika bentrok.

nodes-how-many-times = Berapa kali.

nodes-one-step-in-ms = Satu langkah, dalam ms.

nodes-how-many-strips = Jumlah strip.

nodes-strips-side-by-side-from = Strip berjajar dari kiri ke kanan, atau bertumpuk dari atas ke bawah.

nodes-the-gradient-s-stops-as = Titik warna gradien dalam format #RRGGBB, minimal satu.

nodes-added-to-the-box-on = Ditambahkan ke kotak di semua sisi, dalam piksel.

nodes-where-the-copies-go = Penempatan salinan.

nodes-grid-copies-in-a-row = Kisi: jumlah salinan per baris.

nodes-grid-rows = Kisi: jumlah baris.

nodes-grid-from-one-copy-to = Kisi: jarak antar salinan, sebagai [mendatar, menurun].

nodes-circle-and-path-how-many = Lingkaran dan jalur: jumlah salinan.

nodes-circle-its-radius = Lingkaran: jari-jarinya.

nodes-circle-the-first-copy-s = Lingkaran: sudut salinan pertama dalam derajat berlawanan arah jarum jam dari kanan.

nodes-rotate-and-scale-the-copies = Putar dan skalakan pergeseran salinan mengelilingi posisi unit.

nodes-degrees-counter-clockwise-to-rotate-2453e857 = Derajat berlawanan arah jarum jam untuk memutar pergeseran dan ditambahkan ke sudut.

nodes-scale-the-offsets-in-percent = Skalakan pergeseran, dalam persen.

nodes-how-many-particles = Jumlah partikel.

nodes-the-area-they-spread-over = Area sebarannya.

nodes-the-area-s-width = Lebar area.

nodes-the-area-s-height = Tinggi area.

nodes-one-layout-for-the-whole = Satu tata letak untuk seluruh eksekusi, per baris, per unit (sama di setiap pengulangan dan bingkai), atau per potongan.

nodes-the-span-s-start-null = Awal rentang (null menggunakan awal unit).

nodes-the-span-s-end-null = Akhir rentang (null menggunakan akhir unit).

nodes-the-window-in-ms-the = Jendela perataan dalam ms (0 menonaktifkan penghalusan).

nodes-whether-to-read-the-whole = Membaca seluruh rentang atau satu titik waktu di dalamnya.

nodes-leave-out-highlights-with-no = Lewati sorotan berdurasi nol.

nodes-the-inline-fx-name-empty = Nama inline-fx yang dicocokkan (kosong untuk unit tanpa inline-fx).

nodes-the-number = Angkanya.

nodes-the-text = Teksnya.

nodes-the-colour-as-rrggbb = Warnanya, dalam format #RRGGBB.

nodes-across = Mendatar.

nodes-down = Menurun.

nodes-the-values-at-least-one = Daftar nilai, minimal satu.

nodes-the-place = Posisinya.

nodes-the-operation = Operasinya.

nodes-the-first-operand = Operan pertama.

nodes-the-second-operand = Operan kedua.

nodes-the-third-operand = Operan ketiga.

nodes-the-fourth-operand = Operan keempat.

nodes-the-fifth-operand = Operan kelima.

nodes-the-first-point = Titik pertama.

nodes-the-second-point = Titik kedua.

nodes-the-easing-quadratic-for-ease = Pelengkungan (kuadratik), untuk ease.

nodes-the-relation = Hubungannya.

nodes-the-easing-quadratic = Pelengkungan (kuadratik).

nodes-the-place-from-1 = Posisi, mulai dari 1.

nodes-how-many-places = Jumlah posisi.

nodes-the-smallest-value = Nilai terkecil.

nodes-the-largest-value = Nilai terbesar.

nodes-0-any-value = Ukuran langkah (0 mengizinkan nilai apa pun).

nodes-one-number-for-the-whole = Satu angka untuk seluruh eksekusi, per baris, per unit (sama di setiap pengulangan dan bingkai), atau per potongan.

nodes-added-to-the-start-sylpct = Ditambahkan ke awal (sylpct: dalam persentase).

nodes-added-to-the-end-sylpct = Ditambahkan ke akhir (sylpct: dalam persentase).

nodes-where-the-first-unit-is = Posisi unit pertama.

nodes-the-time-between-places = Jeda waktu antarposisi.

nodes-the-tag-without-its-backslash = Nama tag tanpa garis miring terbalik di depannya.

nodes-its-number = Angkanya.

nodes-its-point-as-x-y = Titiknya, sebagai [x, y].

nodes-its-second-point = Titik keduanya.

nodes-its-colour-as-rrggbb = Warnanya, sebagai #RRGGBB.

nodes-its-alpha-0-opaque-to = Alfanya, 0 (pekat) sampai 255.

nodes-its-text = Teksnya.

nodes-vector-drawing-commands-for-clip = Perintah gambar vektor untuk clip atau iclip.

nodes-seven-fade-values-a1-a2 = Tujuh nilai pudar: a1, a2, a3 (0 sampai 255) dan t1, t2, t3, t4 (ms).

nodes-the-tag-rows-each-a = Baris-baris tag, masing-masing berisi tag, nilainya, dan tanda masukan opsional.

nodes-where-it-starts-as-x = Titik awal, sebagai [x, y].

nodes-where-it-ends = Titik akhir.

nodes-write-t1-and-t2 = Tulis t1 dan t2.

nodes-when-it-ends = Kapan berakhir.

nodes-read-from-and-to-as = Baca from dan to sebagai pergeseran dari posisi unit, diputar dan diskalakan.

nodes-degrees-counter-clockwise-to-rotate-e203cccf = Derajat berlawanan arah jarum jam untuk memutar pergeseran.

nodes-move-the-whole-line-with = Gerakkan seluruh baris dengan \move, atau tiap potongan di dalam Build melalui bayangannya.

nodes-points-along-the-path-as = Titik-titik sepanjang jalur, sebagai x1, y1, x2, y2…

nodes-lua-expression-giving-x-y = Ekspresi Lua yang menghasilkan x, y dari t (0 sampai 1), index, count, dan u.

nodes-how-steps-share-the-piece = Cara langkah membagi waktu potongan: berdasarkan jarak atau merata.

nodes-the-fade-in-in-ms = Pudar masuk, dalam ms.

nodes-the-fade-out-in-ms = Pudar keluar, dalam ms.

nodes-the-acceleration = Akselerasinya.

nodes-the-stops-as-rrggbb-at = Titik henti warna dalam format #RRGGBB, minimal satu.

nodes-how-far-along = Seberapa jauh progresnya.

nodes-the-drawing-commands = Perintah gambar vektor.

nodes-the-p-scale = Skala \p.

nodes-what-one-built-line-holds = Isi satu baris hasil bangun: semua potongan dari baris sumber, atau potongan milik satu unit.

nodes-what-each-piece-means-for = Makna "Setiap potongan" bagi Random dan Particles di bawah Build ini.

nodes-added-to-the-graph-s-3e1738af = Ditambahkan ke seed grafik untuk simpul di bawah Build ini.

nodes-its-place-among-the-emits = Urutannya di antara keluaran untuk satu unit; nilai sama mengikuti urutan grafik.

nodes-the-inner-nodes-and-wires = Simpul dan kabel di dalamnya.

nodes-the-ports-each-a-name = Daftar port, masing-masing berupa nama dan tipe port.

nodes-its-inputs-each-a-name = Masukannya, masing-masing berupa nama dan tipe port.

nodes-a-plus-b = A ditambah B.

nodes-a-minus-b = A dikurangi B.

nodes-a-times-b = A dikali B.

nodes-a-divided-by-b = A dibagi B.

nodes-what-is-left-of-a = Sisa pembagian A oleh B.

nodes-a-to-the-power-of = A pangkat B.

nodes-the-smaller-of-a-and = Nilai lebih kecil antara A dan B.

nodes-the-larger-of-a-and = Nilai lebih besar antara A dan B.

nodes-rounds-a-down-to-a = Membulatkan A ke bawah ke bilangan bulat.

nodes-rounds-a-up-to-a = Membulatkan A ke atas ke bilangan bulat.

nodes-rounds-a-to-the-nearest = Membulatkan A ke bilangan bulat terdekat; setengah dibulatkan ke atas.

nodes-a-without-its-sign = Nilai A tanpa tandanya.

nodes-a-with-its-sign-flipped = Nilai A dengan tanda dibalik.

nodes-the-sine-of-a-degrees = Sinus dari A derajat, dibulatkan ke 6 angka desimal.

nodes-the-cosine-of-a-degrees = Kosinus dari A derajat, dibulatkan ke 6 angka desimal.

nodes-keeps-value-between-low-and = Menjaga Value tetap antara Low dan High.

nodes-the-point-t-of-the = Titik pada posisi T dari A ke B: 0 menghasilkan A, 1 menghasilkan B.

nodes-moves-value-from-one-range = Memetakan Value dari satu rentang ke posisi setara di rentang lain.

nodes-rounds-value-to-the-nearest = Membulatkan Value ke kelipatan Step terdekat.

nodes-1-when-a-is-above = Mengembalikan 1 jika A positif, −1 jika negatif, atau 0.

nodes-the-part-of-a-after = Bagian desimal A setelah koma.

nodes-the-square-root-of-a = Akar kuadrat A. Nilai di bawah 0 mengembalikan 0 dan melaporkan masalah.

nodes-the-natural-log-of-a = Logaritma natural A, dibulatkan ke 6 angka desimal. Nilai 0 atau kurang mengembalikan 0 dan melaporkan masalah.

nodes-raises-e-to-the-power = Menghitung e pangkat A, dibulatkan ke 6 angka desimal.

nodes-the-tangent-of-a-degrees = Tangen dari A derajat, dibulatkan ke 6 angka desimal.

nodes-the-angle-of-the-point = Sudut (X, Y) dalam derajat berlawanan arah jarum jam dari kanan, dibulatkan ke 6 angka desimal.

nodes-how-far-it-is-from = Jarak dari From ke To.

nodes-the-direction-from-from-to = Arah dari From ke To dalam derajat, mengikuti arah putaran \frz: kanan atas adalah 45.

nodes-rises-smoothly-from-low-to = Naik halus dari Low ke High lalu turun lagi saat Phase berjalan dari 0 ke 1, kemudian berulang.

nodes-rises-straight-from-low-to-e663593c = Naik lurus dari Low ke High lalu turun lagi saat Phase berjalan dari 0 ke 1, kemudian berulang.

nodes-low-for-the-first-half = Bernilai Low pada paruh pertama saat Phase berjalan dari 0 ke 1, High pada paruh kedua, lalu berulang.

nodes-rises-straight-from-low-to-71f1ecad = Naik lurus dari Low ke High saat Phase berjalan dari 0 ke 1, lalu kembali ke Low.

nodes-keeps-t-between-0-and = Menjaga T antara 0 dan 1, lalu melengkungkannya sesuai kurva.

nodes-the-graph-s-seed = Seed grafik

nodes-each-line = Setiap baris

nodes-each-unit = Setiap unit

nodes-each-piece = Setiap potongan

nodes-span = Rentang

nodes-start = Awal

nodes-middle = Tengah

nodes-end = Akhir

nodes-the-code = Kodenya.

nodes-its-outputs = Keluarannya.

nodes-units = Unit

nodes-values = Nilai

nodes-math = Matematika

nodes-time = Waktu

nodes-tags = Tag

nodes-colours = Warna

nodes-audio = Audio

nodes-drawings = Gambar vektor

nodes-output = Keluaran

nodes-groups = Grup

nodes-text-to-drawing = Teks ke gambar vektor

nodes-the-text-unwired-the-unit = Teks (bawaannya teks unit sendiri) digambar memakai fon gaya barisnya pada \p1 dari kiri atas teks, seperti text_to_shape milik Yutils. width dan height adalah ukuran teks.

nodes-combine-drawings = Gabungkan gambar vektor

nodes-a-and-b-combined-each = Menggabungkan gambar vektor a dan b (satukan, kurangi a dengan b, irisan, atau eksklusif). Mempertahankan skala \p tiap masukan dan menghasilkan keluaran pada \p1.

nodes-how-to-combine-them = Cara menggabungkannya.

nodes-group-arithmetic = Aritmetika
nodes-group-rounding = Pembulatan
nodes-group-comparison = Perbandingan
nodes-group-waves-trig = Gelombang dan trigonometri
nodes-group-curves-mapping = Kurva dan pemetaan
nodes-group-points = Titik
nodes-group-retime-line = Baris
nodes-group-retime-syl = Suku kata
nodes-group-retime-absolute = Absolut
nodes-group-tag-position = Posisi dan tata letak
nodes-group-tag-colour = Warna dan alfa
nodes-group-tag-border = Garis tepi dan bayangan
nodes-group-tag-font = Fon dan skala
nodes-group-tag-transform = Transformasi dan klip
nodes-group-tag-karaoke = Karaoke

nodes-choice-precision-auto = Otomatis (per tag)
nodes-choice-precision-0 = Bilangan bulat (0)
nodes-choice-precision-1 = 1 desimal
nodes-choice-precision-2 = 2 desimal
nodes-choice-precision-3 = 3 desimal
nodes-choice-precision-4 = 4 desimal
nodes-choice-precision-5 = 5 desimal
nodes-choice-precision-6 = 6 desimal

nodes-choice-unit-syl = Suku kata
nodes-choice-unit-line = Baris
nodes-choice-unit-char = Karakter
nodes-choice-unit-furi = Furigana
nodes-choice-direction-across = Mendatar (kiri ke kanan)
nodes-choice-direction-down = Menurun (atas ke bawah)
nodes-choice-shape-grid = Kisi
nodes-choice-shape-circle = Lingkaran
nodes-choice-shape-path = Jalur
nodes-choice-area-rectangle = Persegi panjang
nodes-choice-area-ellipse = Elips
nodes-choice-noise-gradient = Derau gradien
nodes-choice-noise-value = Derau nilai
nodes-choice-space-screen = Layar
nodes-choice-space-unit = Unit
nodes-choice-pattern-stripes = Garis-garis
nodes-choice-pattern-checkers = Papan catur
nodes-choice-pattern-rings = Cincin
nodes-choice-pattern-linear = Gradien linear
nodes-choice-pattern-radial = Gradien radial
nodes-choice-region-line = Kotak baris
nodes-choice-region-unit = Kotak unit
nodes-choice-region-frame = Seluruh bingkai
nodes-choice-trace-smooth = Halus
nodes-choice-trace-blocky = Kotak-kotak
nodes-choice-layers-stacked = Bertumpuk
nodes-choice-layers-banded = Berpita
nodes-choice-cells-distance = Jarak ke titik terdekat
nodes-choice-cells-edge = Tepi antarsel
nodes-choice-cells-cell = Satu nilai per sel
nodes-choice-mix-mix = Campur
nodes-choice-mix-add = Tambah
nodes-choice-mix-multiply = Kalikan
nodes-choice-mix-minimum = Minimum
nodes-choice-mix-maximum = Maksimum
nodes-choice-image-luma = Luminans
nodes-choice-image-alpha = Alfa
nodes-choice-image-red = Merah
nodes-choice-image-green = Hijau
nodes-choice-image-blue = Biru
nodes-choice-image-once = Sekali
nodes-choice-image-tile = Ubin
nodes-choice-type-number = Angka
nodes-choice-type-text = Teks
nodes-choice-type-colour = Warna
nodes-choice-type-alpha = Alfa
nodes-choice-type-time = Waktu
nodes-choice-ease-linear = Linear
nodes-choice-ease-in = Pelan di awal
nodes-choice-ease-out = Pelan di akhir
nodes-choice-ease-in-out = Pelan di awal dan akhir
nodes-choice-cmp-less = Kurang dari (<)
nodes-choice-cmp-less-or-equal = Kurang dari atau sama dengan (≤)
nodes-choice-cmp-equal = Sama dengan (=)
nodes-choice-cmp-not-equal = Tidak sama dengan (≠)
nodes-choice-cmp-greater-or-equal = Lebih dari atau sama dengan (≥)
nodes-choice-cmp-greater = Lebih dari (>)
nodes-choice-calc-add = Tambah (+)
nodes-choice-calc-subtract = Kurang (−)
nodes-choice-calc-multiply = Kali (×)
nodes-choice-calc-divide = Bagi (÷)
nodes-choice-calc-modulo = Modulo
nodes-choice-calc-power = Pangkat
nodes-choice-calc-square-root = Akar kuadrat
nodes-choice-calc-log = Logaritma natural
nodes-choice-calc-exp = Eksponensial
nodes-choice-calc-absolute = Nilai mutlak
nodes-choice-calc-negate = Negasi
nodes-choice-calc-sign = Tanda
nodes-choice-calc-floor = Bulatkan ke bawah
nodes-choice-calc-ceil = Bulatkan ke atas
nodes-choice-calc-round = Bulatkan
nodes-choice-calc-fraction = Bagian pecahan
nodes-choice-calc-snap = Tempel ke kelipatan
nodes-choice-calc-minimum = Minimum
nodes-choice-calc-maximum = Maksimum
nodes-choice-calc-clamp = Batasi rentang
nodes-choice-calc-sine = Sinus
nodes-choice-calc-cosine = Kosinus
nodes-choice-calc-tangent = Tangen
nodes-choice-calc-atan2 = Sudut (atan2)
nodes-choice-calc-wave-sine = Gelombang sinus
nodes-choice-calc-wave-triangle = Gelombang segitiga
nodes-choice-calc-wave-square = Gelombang persegi
nodes-choice-calc-wave-saw = Gelombang gigi gergaji
nodes-choice-calc-lerp = Interpolasi linear
nodes-choice-calc-map-range = Petakan rentang
nodes-choice-calc-ease = Pelengkungan
nodes-choice-calc-distance = Jarak antartitik
nodes-choice-calc-angle = Sudut antartitik
nodes-choice-retime-line = Seluruh baris
nodes-choice-retime-preline = Sebelum baris
nodes-choice-retime-postline = Setelah baris
nodes-choice-retime-syl = Suku kata
nodes-choice-retime-presyl = Sebelum suku kata
nodes-choice-retime-postsyl = Setelah suku kata
nodes-choice-retime-start2syl = Awal baris ke suku kata
nodes-choice-retime-syl2end = Suku kata ke akhir baris
nodes-choice-retime-sylpct = Persentase suku kata
nodes-choice-retime-set = Atur awal dan akhir
nodes-choice-stagger-centre = Tengah
nodes-choice-move-line = Baris (\move)
nodes-choice-move-pieces = Potongan (jalur bayangan)
nodes-choice-timing-by-length = Berdasarkan jarak
nodes-choice-timing-even = Langkah merata
nodes-choice-combine-unite = Satukan
nodes-choice-combine-subtract = Kurangi
nodes-choice-combine-intersect = Irisan
nodes-choice-combine-exclude = Eksklusif
nodes-choice-unit-text-stripped = Teks biasa
nodes-choice-unit-text-raw = Teks asli dengan tag
nodes-choice-unit-text-none = Tanpa teks
nodes-choice-tag-an = Perataan (\an)
nodes-choice-tag-a = Perataan lama (\a)
nodes-choice-tag-pos = Posisi (\pos)
nodes-choice-tag-org = Titik poros (\org)
nodes-choice-tag-q = Gaya bungkus baris (\q)
nodes-choice-tag-pbo = Pergeseran garis dasar gambar (\pbo)
nodes-choice-tag-c = Warna utama (\c)
nodes-choice-tag-1c = Warna utama (\1c)
nodes-choice-tag-2c = Warna sekunder (\2c)
nodes-choice-tag-3c = Warna garis tepi (\3c)
nodes-choice-tag-4c = Warna bayangan (\4c)
nodes-choice-tag-alpha = Alfa keseluruhan (\alpha)
nodes-choice-tag-1a = Alfa utama (\1a)
nodes-choice-tag-2a = Alfa sekunder (\2a)
nodes-choice-tag-3a = Alfa garis tepi (\3a)
nodes-choice-tag-4a = Alfa bayangan (\4a)
nodes-choice-tag-fade = Pudar kompleks (\fade)
nodes-choice-tag-bord = Garis tepi (\bord)
nodes-choice-tag-xbord = Garis tepi horizontal (\xbord)
nodes-choice-tag-ybord = Garis tepi vertikal (\ybord)
nodes-choice-tag-shad = Kedalaman bayangan (\shad)
nodes-choice-tag-xshad = Bayangan horizontal (\xshad)
nodes-choice-tag-yshad = Bayangan vertikal (\yshad)
nodes-choice-tag-be = Buram tepi (\be)
nodes-choice-tag-blur = Buram Gaussian (\blur)
nodes-choice-tag-fn = Nama fon (\fn)
nodes-choice-tag-fs = Ukuran fon (\fs)
nodes-choice-tag-fscx = Skala horizontal (\fscx)
nodes-choice-tag-fscy = Skala vertikal (\fscy)
nodes-choice-tag-fsp = Jarak huruf (\fsp)
nodes-choice-tag-b = Tebal (\b)
nodes-choice-tag-i = Miring (\i)
nodes-choice-tag-u = Garis bawah (\u)
nodes-choice-tag-s = Coret (\s)
nodes-choice-tag-fe = Pengodean fon (\fe)
nodes-choice-tag-r = Atur ulang gaya (\r)
nodes-choice-tag-fr = Rotasi (\fr)
nodes-choice-tag-frx = Rotasi X (\frx)
nodes-choice-tag-fry = Rotasi Y (\fry)
nodes-choice-tag-frz = Rotasi Z (\frz)
nodes-choice-tag-fax = Kemiringan X (\fax)
nodes-choice-tag-fay = Kemiringan Y (\fay)
nodes-choice-tag-clip = Klip (\clip)
nodes-choice-tag-iclip = Klip terbalik (\iclip)
nodes-choice-tag-p = Skala gambar (\p)
nodes-choice-tag-raw = Tag mentah
nodes-choice-tag-k = Karaoke (\k)
nodes-choice-tag-kf = Isi karaoke (\kf)
nodes-choice-tag-ko = Garis tepi karaoke (\ko)
nodes-choice-tag-K = Isi karaoke (\K)
nodes-choice-tag-kt = Waktu karaoke (\kt)
nodes-choice-search-placeholder = Cari pilihan…
nodes-choice-no-matches = Tidak ada pilihan yang cocok
nodes-field-a = A
nodes-field-accel = Akselerasi
nodes-field-alpha = Alfa
nodes-field-amount = Jumlah
nodes-field-anchor = Jangkar
nodes-field-angle = Sudut
nodes-field-area = Area
nodes-field-b = B
nodes-field-c = C
nodes-field-cell = Sel
nodes-field-code = Kode
nodes-field-colour = Warna
nodes-field-colours = Warna
nodes-field-columns = Kolom
nodes-field-count = Jumlah
nodes-field-d = D
nodes-field-detail = Detail
nodes-field-direction = Arah
nodes-field-drawing = Gambar vektor
nodes-field-e = E
nodes-field-ease = Pelengkungan
nodes-field-end = Akhir
nodes-field-end-offset = Pergeseran akhir
nodes-field-fade = Pudar
nodes-field-fade-in = Pudar masuk
nodes-field-fade-out = Pudar keluar
nodes-field-from = Dari
nodes-field-fx = Efek
nodes-field-height = Tinggi
nodes-field-high = Tinggi
nodes-field-index = Indeks
nodes-field-invert = Balikkan
nodes-field-jitter = Getaran
nodes-field-keep-tags = Pertahankan tag
nodes-field-kind = Jenis
nodes-field-layer = Lapisan
nodes-field-layers = Lapisan
nodes-field-levels = Tingkat
nodes-field-low = Rendah
nodes-field-max = Maks
nodes-field-min = Min
nodes-field-mode = Mode
nodes-field-octaves = Oktaf
nodes-field-offset = Pergeseran
nodes-field-op = Operasi
nodes-field-order = Urutan
nodes-field-channel = Saluran
nodes-field-file = Berkas
nodes-field-repeat = Pengulangan
nodes-field-output = Keluaran
nodes-field-p = Skala gambar
nodes-field-padding = Jarak tepi
nodes-field-path = Jalur
nodes-field-path-expression = Ekspresi jalur
nodes-field-per = Per
nodes-field-period = Periode
nodes-field-point = Titik
nodes-field-point2 = Titik kedua
nodes-field-precision = Presisi
nodes-field-progress = Progres
nodes-field-q = Gaya bungkus baris
nodes-field-radius = Jari-jari
nodes-field-ratio = Rasio
nodes-field-region = Wilayah
nodes-field-relative = Relatif
nodes-field-rotation = Rotasi
nodes-field-roughness = Kekasaran
nodes-field-rows = Baris
nodes-field-scale = Skala
nodes-field-scope = Cakupan
nodes-field-seed = Seed
nodes-field-shape = Bentuk
nodes-field-size = Ukuran
nodes-field-skip-blank = Lewati kosong
nodes-field-smoothing = Penghalusan
nodes-field-space = Ruang
nodes-field-spacing = Jarak
nodes-field-start = Awal
nodes-field-start-angle = Sudut awal
nodes-field-start-offset = Pergeseran awal
nodes-field-step = Langkah
nodes-field-strips = Strip
nodes-field-t1 = Waktu mulai
nodes-field-t2 = Waktu selesai
nodes-field-tag = Tag
nodes-field-tags = Tag
nodes-field-text = Teks
nodes-field-threshold = Ambang
nodes-field-time = Waktu
nodes-field-timed = Berwaktu
nodes-field-timing = Pengaturan waktu
nodes-field-to = Ke
nodes-field-tolerance = Toleransi
nodes-field-type = Tipe
nodes-field-unit = Unit
nodes-field-unit-text = Teks unit
nodes-field-value = Nilai
nodes-field-values = Daftar nilai
nodes-field-when = Kapan
nodes-field-width = Lebar
nodes-field-x = X
nodes-field-y = Y

nodes-decimal-places-for-generated-tag = Angka desimal untuk nilai tag yang dihasilkan (otomatis memakai bawaan tiap tag).

nodes-texture-levels = Tingkat tekstur
nodes-each-unit-once-per-level = Setiap unit sekali per tingkat tekstur, dirunut di suatu wilayah menjadi gambar vektor: tingkat k mencakup area dengan nilai tekstur pada atau di atas ambangnya (bertumpuk) atau hanya sampai tingkat berikutnya (berpita). Tingkat tanpa luas tidak menghasilkan unit. Gambar memakai piksel skrip, untuk \an7\pos(0,0).
nodes-how-many-levels = Jumlah tingkat.
nodes-the-levels-colours-as-a = Warna tingkat sebagai gradien dalam format #RRGGBB, minimal satu.
nodes-what-area-is-traced-the = Wilayah yang dirunut: kotak baris unit, kotak unit itu sendiri (keduanya diperluas jarak tepi), atau seluruh resolusi skrip.
nodes-added-to-a-line-or = Ditambahkan ke kotak baris atau unit di semua sisi, dalam piksel.
nodes-the-sampling-grid-s-step = Langkah kisi pencuplikan, dalam piksel.
nodes-how-far-a-simplified-outline = Batas penyimpangan garis tepi yang disederhanakan, dalam piksel.
nodes-traced-outlines-or-one-rectangle = Garis tepi terunut, atau satu persegi panjang per deret sel setingkat.
nodes-each-level-on-top-of = Setiap tingkat menumpuk di atas tingkat bawahnya, atau tiap piksel hanya masuk satu tingkat.
nodes-the-drawings-p-scale = Skala \p gambar vektor.
nodes-trace = Runut
nodes-where-a-texture-is-at = Area dengan nilai tekstur pada atau di atas ambang, dirunut di suatu wilayah menjadi satu gambar vektor seperti Tingkat tekstur merunut satu tingkat: untuk Gabungkan gambar vektor, jalur Susunan, atau tag \clip. Gambar memakai piksel skrip.
nodes-the-value-from-which-the = Nilai batas mulai dianggap bagian dalam tekstur.
nodes-noise = Derau
nodes-seeded-noise-from-0-to = Derau ber-seed dari 0 sampai 1: derau gradien atau derau nilai, dijumlahkan lintas oktaf. Masukan Waktu menggesernya sepanjang sumbu ketiga. Seed grafik, simpul, dan cakupan yang sama menghasilkan tekstur identik di setiap eksekusi dan platform.
nodes-where-the-noise-is-along = Posisi derau di sepanjang sumbu ketiganya, dalam ms.
nodes-moves-the-pattern-by-this = Menggeser pola sejauh piksel ini sebelum pencuplikan.
nodes-improved-gradient-noise-or-value = Derau gradien yang disempurnakan, atau derau nilai.
nodes-pixels-per-feature = Piksel per fitur.
nodes-octaves-summed-1-plain-noise = Jumlah oktaf yang dijumlahkan (1 untuk derau biasa).
nodes-each-octave-s-strength-against = Kekuatan tiap oktaf dibanding oktaf sebelumnya.
nodes-each-octave-s-frequency-against = Frekuensi tiap oktaf dibanding oktaf sebelumnya.
nodes-the-ms-one-unit-of = Durasi dalam ms untuk satu satuan evolusi derau.
nodes-one-pattern-for-the-whole = Satu pola untuk seluruh eksekusi, per baris, per unit, atau per potongan.
nodes-sample-at-script-pixels-so = Cuplik pada ruang skrip (pola tetap diam) atau ruang unit (pola bergerak bersama unit).
nodes-pattern = Pola
nodes-an-exact-pattern-from-0 = Pola eksak dari 0 sampai 1: garis-garis, papan catur, cincin, atau gradien linear maupun radial dari `from` (0) ke `to` (1).
nodes-the-pattern = Polanya.
nodes-pixels-per-repeat = Piksel per pengulangan.
nodes-degrees-counter-clockwise = Derajat berlawanan arah jarum jam.
nodes-the-share-of-each-repeat = Bagian dari setiap pengulangan yang bernilai 1, untuk garis-garis, papan catur, dan cincin.
nodes-where-a-linear-or-radial-fc616378 = Titik bernilai 0 pada gradien linear atau radial, serta pusat cincin.
nodes-where-a-linear-or-radial-9360ed86 = Titik bernilai 1 pada gradien linear atau radial.
nodes-sample = Cuplik
nodes-a-texture-s-value-at = Nilai tekstur pada suatu titik, dari 0 sampai 1.
nodes-where-to-read-the-texture = Lokasi pembacaan tekstur, dalam piksel skrip.
nodes-cells = Sel
nodes-seeded-cell-noise-from-0 = Derau sel ber-seed dari 0 sampai 1: satu titik acak per sel, menghasilkan jarak ke titik terdekat, tepi antarsel (jarak terdekat kedua dikurangi jarak terdekat), atau satu nilai rata per sel.
nodes-pixels-per-cell = Piksel per sel.
nodes-how-far-each-point-may = Pergeseran maksimum dari pusat tiap sel (0 menghasilkan kisi teratur).
nodes-the-distance-to-the-nearest = Jarak ke titik terdekat, tepi antarsel, atau satu nilai per sel.
nodes-mix = Campur
nodes-two-textures-combined-point-by = Dua tekstur digabung titik demi titik, dibatasi 0 sampai 1: dicampur sesuai jumlah, ditambah, dikali, atau dipilih nilai terkecil maupun terbesarnya.
nodes-how-much-of-b-0 = Porsi b: 0 menghasilkan a, 1 menghasilkan b.
nodes-adjust = Sesuaikan
nodes-a-texture-s-values-with = Memetakan ulang nilai tekstur dari rendah–tinggi ke 0–1, dibatasi rentang, dengan pembalikan opsional.
nodes-the-value-that-becomes-0 = Nilai yang menjadi 0.
nodes-the-value-that-becomes-1 = Nilai yang menjadi 1.
nodes-turn-0-into-1-and = Ubah 0 menjadi 1 dan 1 menjadi 0.
nodes-image = Gambar
nodes-an-image-file-beside-the = Mencuplik berkas gambar di sebelah dokumen (0 sampai 1) untuk dirunut menjadi gambar vektor. Tidak dapat diekspor ke baris templat.
nodes-relative-path-to-an-image = Jalur relatif ke berkas gambar di sebelah dokumen.
nodes-image-size-as-a-percentage = Ukuran gambar sebagai persentase pikselnya.
nodes-which-channel-of-the-image = Saluran gambar yang dicuplik.
nodes-place-the-image-once-or = Tempatkan gambar sekali atau ulangi seperti ubin di kedua arah.
nodes-textures = Tekstur
