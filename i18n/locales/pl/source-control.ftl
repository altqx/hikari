source-control-panel-title = Kontrola wersji
source-control-pull-requests-title = Pull requesty
source-control-start-repository = Utwórz repozytorium
source-control-clone-repository = Klonuj repozytorium…
source-control-switch-branch = Przełącz gałąź…
source-control-clone-help = Kopiuje repozytorium z serwera Git i otwiera je jako projekt
source-control-show-help = Pokazuje zmienione pliki, commity i gałęzie projektu
source-control-pull = Pobierz
source-control-push = Wypchnij
source-control-commit = Zatwierdź
source-control-commit-all = Zatwierdź wszystko
source-control-merge-conflicts = Konflikty scalania
source-control-staged-changes = Przygotowane zmiany
source-control-changes = Zmiany
source-control-branches = Gałęzie
source-control-stashes = Schowki
source-control-stage-all = Przygotuj wszystko
source-control-unstage-all = Cofnij przygotowanie wszystkiego
source-control-discard-all = Odrzuć wszystko…
source-control-pr-filter-placeholder = Filtruj według tytułu, autora lub #
source-control-pr-this-branch = Ta gałąź
source-control-pr-waiting-review = Oczekujące na Twój przegląd
source-control-pr-yours = Twoje
source-control-pr-all-open = Wszystkie otwarte
source-control-pr-create = Utwórz pull request…
source-control-pr-publish-and-create = Opublikuj gałąź i utwórz pull request…
source-control-mr-create = Utwórz merge request…
source-control-mr-publish-and-create = Opublikuj gałąź i utwórz merge request…
source-control-sign-in = Zaloguj się
source-control-connect-host = Połącz z tym serwerem…
source-control-changes-lines = Linijki
source-control-changes-raw = Surowy tekst
source-control-merge-finish = Zakończ
source-control-merge-take-yours = Wybierz Twoje
source-control-merge-take-theirs = Wybierz ich
source-control-merge-take-both = Wybierz oba
source-control-merge-base = Baza
source-control-merge-yours = Twoje
source-control-merge-theirs = Ich
source-control-merge-conflicts-only = Konflikty
source-control-merge-all-changes = Wszystkie zmiany
source-control-commit-disabled-conflicts = Najpierw rozwiąż konflikty scalania
source-control-commit-disabled-no-message = Wpisz wiadomość commita
source-control-commit-disabled-no-changes = Brak zmian do zatwierdzenia
source-control-switch-branch-tooltip = Przełącz gałąź ({ $branch })
source-control-changes-tab-title = { $file } · Zmiany
source-control-merge-tab-title = { $file } · Scalanie
source-control-pr-state-open = Otwarty
source-control-pr-state-draft = Szkic
source-control-pr-state-merged = Scalony
source-control-pr-state-closed = Zamknięty
source-control-merge-all-resolved = Wszystkie konflikty rozwiązane
source-control-merge-conflicts-left =
    { $count ->
        [one] Pozostał { $count } konflikt
        [few] Pozostały { $count } konflikty
       *[other] Pozostało { $count } konfliktów
    }
source-control-merged-alone =
    { $count ->
        [one] { $count } zmiana scaliła się automatycznie
        [few] { $count } zmiany scaliły się automatycznie
       *[other] { $count } zmian scaliło się automatycznie
    }
source-control-merge-conflict-number = Konflikt { $number } z { $count }
source-control-made-from-line = Wygenerowana linijka, utworzona z linijki { $number }
source-control-previous-conflict = Poprzedni konflikt
source-control-next-conflict = Następny konflikt
source-control-resolve-conflicts = Rozwiąż konflikty
source-control-merge-edit = Edytuj…
source-control-merge-edit-label = Scalony tekst
source-control-merge-use-text = Użyj tego tekstu
source-control-merge-stop-editing = Anuluj
source-control-merge-bad-text = Ten tekst nie pasuje do oczekiwanego formatu. Zachowaj pierwotną strukturę linijki.
source-control-merge-open-as-text = Otwórz jako tekst
source-control-merge-stashed = Odłożone zmiany
source-control-merge-no-conflicts = Wszystko scaliło się automatycznie. Kliknij Zakończ, aby zapisać i przygotować plik.
source-control-merge-same-as-yours = Taki sam wynik jak Twój
source-control-merge-file-rewritten = Plik zmienił się od otwarcia tej zakładki. Zakończ go nadpisze.
source-control-merge-file-deleted = Jedna ze stron usunęła ten plik. Oznacz go jako rozwiązany, aby pozostał usunięty.
source-control-merge-cannot-open = Nie udało się otworzyć scalania
source-control-merge-finish-failed = Nie udało się zakończyć scalania
source-control-merge-unsaved = Ten plik ma niezapisane zmiany w innej zakładce. Najpierw je zapisz lub cofnij.
source-control-leave-merge-title = Zamknij scalanie
source-control-leave-merge-question = Zamknąć tę zakładkę? Twoje rozwiązania konfliktów zostaną utracone.
source-control-leave-merge-now = Zamknij
source-control-merge-removed = (usunięto)
source-control-merge-absent = (brak)
source-control-merge-resolved-yours = Rozwiązano: Twoje
source-control-merge-resolved-theirs = Rozwiązano: ich
source-control-merge-resolved-both = Rozwiązano: oba
source-control-merge-resolved-edited = Rozwiązano: edytowane
source-control-merge-unresolved = Nierozwiązany
source-control-no-repository = Otwórz folder lub plik w repozytorium Git, aby zobaczyć jego zmiany
source-control-folder-has-no-repository = Ten folder nie znajduje się jeszcze w repozytorium Git
source-control-open-folder = Otwórz folder…
source-control-wide-repository = Pliki tutaj należą do repozytorium { $name }
source-control-wide-repository-detail = To repozytorium obejmuje Twój folder domowy lub cały dysk, więc HikariSub nie otwiera go automatycznie.
source-control-open-repository = Otwórz to repozytorium
source-control-repository = Repozytorium
source-control-cannot-read = Git nie mógł odczytać tego repozytorium
source-control-cannot-watch = Zmiany wprowadzone przez inne programy nie pojawią się automatycznie
source-control-refresh = Odśwież
source-control-git-missing = Git nie jest zainstalowany
source-control-git-missing-detail = Kontrola wersji wymaga Gita { $name } lub nowszego.
source-control-git-too-old = Git { $version } jest zbyt stary: HikariSub wymaga wersji { $needed } lub nowszej
source-control-install-git = Jak zainstalować Gita
source-control-choose-git = Wybierz program git…
source-control-check-again = Sprawdź ponownie
source-control-cancel = Anuluj
source-control-and-more = … i jeszcze { $count }

source-control-untrusted-banner = Zaufaj { $name }, aby zatwierdzać, pobierać i wypychać zmiany
source-control-trust-first = Najpierw zaufaj temu folderowi
source-control-needs-repository = Najpierw otwórz plik lub folder w repozytorium Git
source-control-publish-git-is-busy = Git jest zajęty w tym repozytorium. Poczekaj, aż zakończy działanie.
source-control-publish-needs-commit = Przed opublikowaniem utwórz pierwszy commit
source-control-publish-needs-branch = Najpierw przełącz na gałąź
source-control-publish-has-remote = To repozytorium ma już zdalne źródło. Wypchnij wysyła tam Twoje commity.
source-control-trust-to-commit = Zaufaj temu folderowi, aby zatwierdzać
source-control-merge-in-progress =
    { $conflicts ->
        [0] Scalanie { $name } do { $into }: zatwierdź, aby zakończyć
        [one] Scalanie { $name } do { $into }: { $conflicts } plik ma konflikty
        [few] Scalanie { $name } do { $into }: { $conflicts } pliki mają konflikty
       *[other] Scalanie { $name } do { $into }: { $conflicts } plików ma konflikty
    }
source-control-unnamed-merge-in-progress =
    { $conflicts ->
        [0] Scalanie do { $into }: zatwierdź, aby zakończyć
        [one] Scalanie do { $into }: { $conflicts } plik ma konflikty
        [few] Scalanie do { $into }: { $conflicts } pliki mają konflikty
       *[other] Scalanie do { $into }: { $conflicts } plików ma konflikty
    }
source-control-rebase-in-progress =
    { $conflicts ->
        [0] Rebase { $name }: kontynuuj, aby zakończyć
        [one] Rebase { $name }: { $conflicts } plik ma konflikty
        [few] Rebase { $name }: { $conflicts } pliki mają konflikty
       *[other] Rebase { $name }: { $conflicts } plików ma konflikty
    }
source-control-abort-merge = Przerwij scalanie…
source-control-abort-rebase = Przerwij rebase…

source-control-message = Wiadomość commita
source-control-write-message = Napisz wiadomość commita
source-control-stop-writing-message = Zatrzymaj pisanie wiadomości
source-control-writing-message = Odczytywanie zmian…
source-control-write-message-failed = Nie udało się napisać wiadomości
source-control-message-all-kept = Nic nie wysłano, ponieważ wszystkie zmienione pliki są wykluczone z AI.
source-control-message-files-kept =
    { $count ->
        [one] { $count } plik wykluczony z AI
        [few] { $count } pliki wykluczone z AI
       *[other] { $count } plików wykluczonych z AI
    }
source-control-ai-said-nothing = Model zwrócił pustą odpowiedź. Spróbuj ponownie.
source-control-ai-no-answer = Nie otrzymano odpowiedzi. Spróbuj ponownie.
source-control-message-placeholder = Wiadomość ({ $key }, aby zatwierdzić na { $branch })
source-control-commit-and-push = Zatwierdź i wypchnij
source-control-continue-rebase = Kontynuuj rebase
source-control-more-ways-to-commit = Więcej opcji zatwierdzania
source-control-only-media = Przygotuj wszystko pomija pliki wideo i audio. Przygotuj je osobno, aby je zatwierdzić.
source-control-left-out = Pominięto przez „Przygotuj wszystko”
source-control-nothing-staged-now = Nic nie zostało przygotowane do zatwierdzenia
source-control-amend = Popraw ostatni commit
source-control-undo-commit = Cofnij ostatni commit

source-control-remote-branches = Zdalne gałęzie
source-control-tags = Tagi
source-control-modified = zmodyfikowany
source-control-added = dodany
source-control-new = nowy
source-control-deleted = usunięty
source-control-renamed = zmieniona nazwa
source-control-in-conflict = konflikt
source-control-upstream-gone = usunięta zdalnie
source-control-just-now = Przed chwilą
source-control-minutes-ago =
    { $count ->
        [one] { $count } minutę temu
        [few] { $count } minuty temu
       *[other] { $count } minut temu
    }
source-control-hours-ago =
    { $count ->
        [one] { $count } godzinę temu
        [few] { $count } godziny temu
       *[other] { $count } godzin temu
    }
source-control-days-ago =
    { $count ->
        [one] { $count } dzień temu
        [few] { $count } dni temu
       *[other] { $count } dni temu
    }

source-control-open-changes = Otwórz zmiany
source-control-open-file = Otwórz plik
source-control-stage = Przygotuj
source-control-unstage = Cofnij przygotowanie
source-control-mark-resolved = Oznacz jako rozwiązany
source-control-discard-ellipsis = Odrzuć…
source-control-add-to-gitignore = Dodaj do .gitignore
source-control-copy-path = Kopiuj ścieżkę
source-control-show-in-folder = Pokaż w folderze
source-control-show-in-explorer = Pokaż w Eksploratorze
source-control-settings = Ustawienia…
source-control-switch-to = Przełącz na
source-control-new-branch = Nowa gałąź…
source-control-new-branch-from-here = Nowa gałąź stąd…
source-control-merge-into-current = Scal z bieżącą gałęzią
source-control-rename-branch = Zmień nazwę…
source-control-delete-branch = Usuń…
source-control-stash = Schowek
source-control-stash-changes = Odłóż zmiany
source-control-stash-staged = Odłóż przygotowane zmiany
source-control-stash-apply-latest = Zastosuj najnowszy
source-control-stash-pop-latest = Zastosuj i usuń najnowszy
source-control-stash-apply = Zastosuj
source-control-stash-pop = Zastosuj i usuń
source-control-stash-drop = Usuń…
source-control-stash-show = Pokaż zmiany
source-control-stash-show-failed = Nie udało się odczytać schowka

source-control-fetching = Pobieranie ze zdalnego…
source-control-pulling = Pobieranie…
source-control-pushing = Wypychanie…
source-control-staging = Przygotowywanie…
source-control-thread-changes = AI modyfikuje repozytorium…
source-control-plugin-changes = Wtyczka modyfikuje repozytorium…
source-control-unstaging = Cofanie przygotowania…
source-control-discarding = Odrzucanie…
source-control-committing = Zatwierdzanie…
source-control-undoing-commit = Cofanie ostatniego commita…
source-control-rebasing = Wykonywanie rebase…
source-control-switching = Przełączanie gałęzi…
source-control-renaming = Zmiana nazwy…
source-control-deleting = Usuwanie…
source-control-merging = Scalanie…
source-control-going-back = Cofanie…
source-control-aborting = Przerywanie…
source-control-stashing = Odkładanie do schowka…
source-control-applying-stash = Stosowanie schowka…

source-control-fetch-failed = Nie udało się pobrać ze zdalnego
source-control-pull-failed = Pobieranie zatrzymane
source-control-push-failed = Nie udało się wypchnąć
source-control-clone-failed = Nie udało się sklonować repozytorium
source-control-stage-failed = Nie udało się przygotować
source-control-unstage-failed = Nie udało się cofnąć przygotowania
source-control-ignore-failed = Nie udało się dodać do .gitignore
source-control-discard-failed = Nie udało się odrzucić zmian
source-control-commit-failed = Nie udało się zatwierdzić
source-control-undo-commit-failed = Nie udało się cofnąć ostatniego commita
source-control-rebase-failed = Rebase zatrzymany
source-control-switch-failed = Nie udało się przełączyć gałęzi
source-control-create-branch-failed = Nie udało się utworzyć gałęzi
source-control-rename-branch-failed = Nie udało się zmienić nazwy gałęzi
source-control-delete-branch-failed = Nie udało się usunąć gałęzi
source-control-merge-failed = Scalanie zatrzymane
source-control-go-back-failed = Nie udało się cofnąć
source-control-moved-since = Gałąź lub przygotowane zmiany są już inne niż wtedy, więc niczego nie cofnięto.
source-control-abort-failed = Nie udało się przerwać
source-control-stash-failed = Nie udało się odłożyć zmian
source-control-apply-stash-failed = Nie udało się zastosować całego schowka
source-control-drop-stash-failed = Nie udało się usunąć schowka
source-control-save-failed = Nie udało się zapisać dokumentu
source-control-start-failed = Nie udało się utworzyć repozytorium
source-control-has-conflicts = Niektóre pliki mają konflikty. Rozwiąż je w sekcji Konflikty scalania.
source-control-took-too-long = Polecenie Git trwało zbyt długo i zostało zatrzymane
source-control-git-was-busy = Inne polecenie Git korzystało z tego repozytorium. Spróbuj ponownie.
source-control-not-staged-again = Twoje zmiany wróciły, ale wcześniej przygotowane pliki nie są już przygotowane.
source-control-loose-commits-title = Zachować te commity?
source-control-loose-commits-question =
    { $count ->
        [one] { $count } commit nie znajduje się na żadnej gałęzi. Po opuszczeniu nie będzie tu widoczny.
        [few] { $count } commity nie znajdują się na żadnej gałęzi. Po opuszczeniu nie będą tu widoczne.
       *[other] { $count } commitów nie znajduje się na żadnej gałęzi. Po opuszczeniu nie będą tu widoczne.
    }
source-control-loose-commits-leave = Opuść bez nich
source-control-unmerged-title = Oznaczyć jako rozwiązany?
source-control-unmerged-question = { $name } nadal wygląda na niescalony: zawiera znaczniki konfliktu Git albo zmiany tylko jednej strony.
source-control-unmerged-anyway = Oznacz mimo to
source-control-still-stashed = Nie udało się przywrócić Twoich zmian na tej gałęzi. Są bezpieczne w najnowszym schowku.
source-control-stash-message = HikariSub: odłożone zmiany
source-control-stash-left-behind = Twoje odłożone zmiany nadal znajdują się w najnowszym schowku. Użyj Zastosuj i usuń, aby je przywrócić.

source-control-discard-title = Odrzuć zmiany
source-control-discard = Odrzuć
source-control-discard-question =
    { $count ->
        [one] Odrzucić zmiany w { $count } pliku? Tej operacji nie można cofnąć. Nowy plik trafi do kosza.
        [few] Odrzucić zmiany w { $count } plikach? Tej operacji nie można cofnąć. Nowe pliki trafią do kosza.
       *[other] Odrzucić zmiany w { $count } plikach? Tej operacji nie można cofnąć. Nowe pliki trafią do kosza.
    }
source-control-abort-merge-title = Przerwij scalanie
source-control-abort-merge-question = Przerwać scalanie? Pliki wrócą do poprzedniego stanu, a rozwiązane konflikty zostaną utracone.
source-control-abort-merge-now = Przerwij scalanie
source-control-abort-rebase-title = Przerwij rebase
source-control-abort-rebase-question = Przerwać rebase? Gałąź wróci do poprzedniego stanu, a rozwiązane konflikty zostaną utracone.
source-control-abort-rebase-now = Przerwij rebase
source-control-drop-stash-title = Usuń schowek
source-control-drop-stash-question = Usunąć „{ $name }”? Jego zmiany zostaną utracone.
source-control-drop-stash-now = Usuń
source-control-delete-branch-title = Usuń gałąź
source-control-delete-branch-question = Usunąć lokalną gałąź { $name }?
source-control-delete-branch-now = Usuń
source-control-delete-unmerged-question = Gałąź { $name } ma niescalone commity. Usunąć mimo to? Te commity mogą zostać utracone.
source-control-delete-anyway = Usuń mimo to
source-control-undo-commit-title = Cofnij ostatni commit
source-control-undo-commit-question = Cofnąć ostatni commit? Jego zmiany pozostaną przygotowane.
source-control-undo-commit-joins-staged = Zostaną przygotowane razem z tym, co już masz przygotowane.
source-control-commit-undone-title = Cofnięto ostatni commit
source-control-commit-undone = Jego zmiany są przygotowane. Git nadal przechowuje ten commit jako { $commit }.
source-control-undo-commit-now = Cofnij commit
source-control-amend-title = Popraw ostatni commit
source-control-amend-anyway = Popraw mimo to
source-control-commit-is-published = Ostatni commit został już wypchnięty do { $name }. Jego poprawienie wymaga wymuszonego wypchnięcia.
source-control-committer-title = Kto zatwierdza?
source-control-committer-about = Git wymaga imienia i adresu e-mail. Są one zapisywane w każdym commicie i widoczne dla każdego z dostępem do repozytorium.
source-control-committer-name = Imię i nazwisko
source-control-committer-email = E-mail
source-control-committer-go = Zapisz i kontynuuj
source-control-no-committer = Git wymaga Twojego imienia i adresu e-mail. Zatwierdź tutaj raz, aby je ustawić.
source-control-merge-title = Scal
source-control-merge-question = Scalić { $name } do { $into }?
source-control-merge-over-changes = Masz niezatwierdzone zmiany. Jeśli scalanie zatrzyma się na konfliktach, przerwanie go może nie przywrócić ich wszystkich.
source-control-merged = Scalono { $name } do { $into }. Poprzednie miejsce tej gałęzi to { $commit }.
source-control-merge-nothing-new = { $name } nie ma nic nowego dla { $into }.
source-control-merge-now = Scal
source-control-lock-title = Repozytorium zablokowane
source-control-lock-question = Git zostawił plik blokady w { $name }, prawdopodobnie po przerwanym poleceniu. HikariSub nie uruchamia tam teraz Gita. Jeśli Git działa w innej aplikacji lub terminalu, poczekaj, aż skończy. W przeciwnym razie usuń blokadę, aby kontynuować. Twoje pliki pozostaną nietknięte.
source-control-lock-remove = Usuń blokadę
source-control-lock-removed = Usunięto blokadę. Spróbuj ponownie.
source-control-lock-not-removed = Nie udało się usunąć blokady. Być może nadal jest używana.
source-control-large-files-title = Duże pliki
source-control-large-file = { $name } ma rozmiar { $size }
source-control-large-files-why = Duże pliki spowalniają repozytorium dla wszystkich.
source-control-track-with-lfs = Śledź przez Git LFS
source-control-commit-anyway = Zatwierdź mimo to
source-control-unsaved-title = Niezapisane zmiany
source-control-unsaved-question =
    { $count ->
        [one] { $count } otwarty dokument ma niezapisane zmiany. Git widzi tylko zapisane pliki.
        [few] { $count } otwarte dokumenty mają niezapisane zmiany. Git widzi tylko zapisane pliki.
       *[other] { $count } otwartych dokumentów ma niezapisane zmiany. Git widzi tylko zapisane pliki.
    }
source-control-save-and-continue = Zapisz i kontynuuj
source-control-stash-and-continue = Odłóż i kontynuuj
source-control-start-title = Utwórz repozytorium
source-control-start-about = Git będzie przechowywać historię tego folderu. Plik .gitignore wykluczy z niej następujące pliki:
source-control-start-now = Utwórz
source-control-start-without-gitignore = Utwórz bez .gitignore
source-control-new-branch-title = Nowa gałąź
source-control-rename-branch-title = Zmień nazwę gałęzi
source-control-branch-name = Nazwa gałęzi
source-control-branch-name-not-allowed = Nieprawidłowa nazwa gałęzi Git. Unikaj spacji i znaków takich jak ~ ^ : ? * [
source-control-branch-name-taken = Gałąź o nazwie { $name } już istnieje

source-control-fetch = Pobierz zdalne
source-control-pull-rebase = Pobierz (rebase)
source-control-publish-branch = Opublikuj gałąź
source-control-pull-first = Zdalna gałąź ma nowsze commity. Najpierw pobierz zmiany.
source-control-no-push-remote = Git nie wie, do którego zdalnego repozytorium wypchnąć. Wypchnij tę gałąź raz w terminalu poleceniem: git push -u <remote> <branch>
source-control-pushed-to-unknown-site = Wypchnięto do { $name }. Aby widzieć tu pull requesty, wybierz „Połącz z tym serwerem…” w panelu Pull requesty.
source-control-sign-in-first = Wypychanie do { $name } wymaga zalogowania.
source-control-use-password = Użyj hasła lub tokenu
source-control-rejected-title = Odrzucono wypchnięcie
source-control-rejected-question = { $name } ma nowsze commity. Najpierw pobierz, a potem wypchnij ponownie.
source-control-pull-and-push = Pobierz i wypchnij
source-control-force-push = Wymuś wypchnięcie (with lease)…
source-control-force-push-title = Wymuś wypchnięcie
source-control-force-push-question = Zastąpić { $name } Twoją gałęzią? Commity obecne tylko na zdalnym serwerze zostaną utracone. Jeśli ktoś wypchnął nowsze commity, których nie pobrano, operacja zostanie anulowana.
source-control-force-push-now = Wymuś wypchnięcie

source-control-sign-in-to = Git wymaga zalogowania do { $name }
source-control-sign-in-as = Git wymaga hasła lub tokenu użytkownika { $user } w { $name }
source-control-sign-in-not-encrypted = To połączenie nie jest szyfrowane. Inni w sieci mogą odczytać Twoje hasło.
source-control-user-name = Nazwa użytkownika
source-control-password-or-token = Hasło lub token
source-control-password = Hasło
source-control-ssh-password-for = SSH wymaga hasła do { $name }
source-control-passphrase-for = SSH wymaga hasła do klucza { $name }
source-control-git-asks = Git pyta: { $name }
source-control-touch-key = Dotknij klucza zabezpieczeń, aby kontynuować
source-control-new-host-title = Nieznany serwer
source-control-new-host-question = Pierwsze połączenie SSH z { $name }. Zaufaj mu tylko wtedy, gdy ten klucz zgadza się z odciskiem właściciela serwera:
source-control-trust-host = Zaufaj temu serwerowi
source-control-no-password-store = Systemowy magazyn haseł jest niedostępny
source-control-not-signed-in = Nie zalogowano lub serwer odrzucił poświadczenia
source-control-server-not-trusted = SSH nie ufa kluczowi serwera. Zobacz szczegóły, aby dowiedzieć się więcej.

source-control-clone-title = Klonuj repozytorium
source-control-clone-now = Klonuj
source-control-clone-address = Adres
source-control-clone-parent = Folder docelowy
source-control-clone-choose = Wybierz…
source-control-clone-name = Nazwa nowego folderu
source-control-clone-trust = Zaufaj temu folderowi
source-control-clone-name-not-allowed = To nie może być nazwa folderu
source-control-clone-name-taken = Plik lub folder o tej nazwie już tam istnieje
source-control-clone-connecting = Łączenie…
source-control-clone-downloading = Pobieranie…
source-control-clone-unpacking = Rozpakowywanie…
source-control-clone-writing = Zapisywanie plików…

source-control-ahead-and-behind = { $ahead } do wypchnięcia, { $behind } do pobrania
source-control-options-git = Git
source-control-options-git-path = Program Git
source-control-options-git-path-help = Zostaw puste, aby użyć systemowej instalacji Gita
source-control-options-git-at = Git { $version } · { $path }
source-control-options-git-bundled = Git { $version } · dołączony do HikariSub
source-control-options-fetching = Pobieranie zdalne
source-control-options-fetch = Pobieraj zdalne automatycznie
source-control-options-fetch-help = Sprawdza nowe commity co 5 minut i po powrocie do HikariSub. Nigdy nie prosi o logowanie.

source-control-disk-and-staged = Na dysku ↔ przygotowane
source-control-staged-and-commit = Przygotowane ↔ ostatni commit
source-control-disk-and-before-merge = Na dysku, ze znacznikami konfliktu ↔ przed scalaniem
source-control-commit-and-parent = Commit { $name } ↔ jego rodzic
source-control-stashed-and-before = W schowku ↔ poprzedni commit
source-control-previous-change = Poprzednia zmiana
source-control-next-change = Następna zmiana
source-control-changes-mode = Pokaż zmiany jako
source-control-changes-layout = Układ
source-control-inline = W jednej kolumnie
source-control-side-by-side = Obok siebie
source-control-unchanged-lines =
    { $count ->
        [one] { $count } niezmieniona linijka
        [few] { $count } niezmienione linijki
       *[other] { $count } niezmienionych linijek
    }
source-control-unchanged-text-lines =
    { $count ->
        [one] { $count } niezmieniony wiersz
        [few] { $count } niezmienione wiersze
       *[other] { $count } niezmienionych wierszy
    }
source-control-column-start = Początek
source-control-column-end = Koniec
source-control-column-style = Styl
source-control-column-actor = Aktor
source-control-column-effect = Efekt
source-control-column-layer = Warstwa
source-control-column-margins = Marginesy
source-control-column-text = Tekst
source-control-became-comment = Teraz komentarz
source-control-became-dialogue = Już nie komentarz
source-control-no-differences = Obie strony są identyczne
source-control-no-file = brak pliku
source-control-megabytes = { $size } MB
source-control-binary-file = Plik binarny · { $old } → { $new }
source-control-file-too-large = Ten plik jest za duży do porównania · { $old } → { $new }
source-control-stage-line = Przygotuj tę linijkę
source-control-stage-change = Przygotuj tę zmianę
source-control-unstage-line = Cofnij przygotowanie tej linijki
source-control-unstage-change = Cofnij przygotowanie tej zmiany
source-control-discard-line = Odrzuć tę linijkę…
source-control-discard-change = Odrzuć tę zmianę…
source-control-discard-line-title = Odrzuć zmianę tej linijki
source-control-discard-line-question = Przywrócić tę linijkę? Tej operacji nie można cofnąć.
source-control-discard-change-title = Odrzuć tę zmianę
source-control-discard-change-question = Przywrócić tę zmianę? Tej operacji nie można cofnąć.
source-control-changed-meanwhile = Plik zmienił się od załadowania tego widoku, więc nic nie zastosowano. Wczytaj ponownie i spróbuj jeszcze raz.

source-control-compare-rows-with = Porównaj wiersze z…
source-control-last-commit = Ostatni commit (HEAD)
source-control-recent-commits = Ostatnie commity
source-control-added-since = Dodano od { $name }
source-control-changed-since = Zmieniono od { $name }: { $fields }
source-control-removed-since =
    { $count ->
        [one] Usunięto { $count } linijkę od { $name }
        [few] Usunięto { $count } linijki od { $name }
       *[other] Usunięto { $count } linijek od { $name }
    }
source-control-field-comment = Komentarz

source-control-line-history = Historia linijki…
source-control-line-history-failed = Nie udało się odczytać historii linijki
source-control-not-committed-yet = Jeszcze niezatwierdzone
source-control-line-added = Dodano
source-control-line-changed-text = { $fields } · „{ $old }” → „{ $new }”
source-control-line-converted-from = Skonwertowano z { $name }
source-control-line-not-found-before = Brak dopasowania tej linijki we wcześniejszych commitach
source-control-line-more-before = Mogą istnieć starsze zmiany
source-control-line-shallow-clone = Ten klon nie ma starszych commitów

source-control-set-up-drivers = Scalaj napisy przez HikariSub…
source-control-drivers-title = Scalaj napisy przez HikariSub
source-control-drivers-question =
    Git będzie scalać i porównywać pliki .ass i .hss w tym repozytorium linijka po linijce, również z terminala. Zaktualizuje to .git/config w tym klonie o ścieżkę do HikariSub.

    Git przestanie również konwertować końce wierszy dla tych plików i ponownie odtworzy niezmienione pliki, których końce zostały przekonwertowane.
source-control-drivers-lines =
    Dodaje te wiersze do .gitattributes w osobnym commicie:

    { $lines }
source-control-drivers-now = Skonfiguruj
source-control-drivers-missing = To repozytorium scala napisy przez HikariSub. Skonfiguruj to dla tego klonu.
source-control-define-drivers = Skonfiguruj
source-control-setting-up-drivers = Konfigurowanie…
source-control-drivers-failed = Nie udało się skonfigurować scalania przez HikariSub
source-control-drivers-unavailable = Git nie może uruchomić HikariSub z tego formatu pakietu
source-control-drivers-done = Git scala teraz i porównuje napisy tutaj za pomocą HikariSub.
source-control-attributes-not-committed = Plik .gitattributes miał już zmiany, więc nie został jeszcze zatwierdzony.
source-control-attributes-commit-failed = Nie udało się zatwierdzić .gitattributes: { $reason }
source-control-attributes-kept =
    Te wiersze w .gitattributes już definiują inny sterownik i pozostają bez zmian:
    { $name }
source-control-line-ends-left =
    Te pliki zachowują na razie swoje końce wierszy:
    { $name }
source-control-line-ends-failed = Nie wszystkie pliki udało się ponownie odtworzyć: { $reason }
source-control-left-has-changes = ma zmiany
source-control-left-has-unsaved-edits = ma niezapisane zmiany
source-control-left-failed = nie udało się go zastąpić

source-control-accounts-sites = Serwisy Git
source-control-accounts-keywords = GitHub, GitLab, Codeberg, Forgejo, Gitea, logowanie, token
source-control-accounts-about = Twoje konta na serwerach Git, używane do klonowania, pobierania, wypychania i pull requestów. Tokeny pozostają w systemowym magazynie haseł.
source-control-account-signed-out = Nie zalogowano
source-control-account-signed-in = Zalogowano jako { $name }
source-control-account-until-closed = Zalogowano jako { $name } do zamknięcia HikariSub
source-control-account-sign-in = Zaloguj się…
source-control-account-sign-out = Wyloguj się
source-control-sign-out-failed = Nie udało się wylogować
source-control-remove-host = Usuń
source-control-connect-another = Połącz inny serwis…
source-control-account-sign-in-title = Logowanie
source-control-type-this-code = Wpisz ten kod na stronie serwisu
source-control-copy-code = Kopiuj
source-control-open-page = Otwórz { $name }
source-control-open-page-again = Otwórz stronę ponownie
source-control-code-ends-in = Kod wygasa za { $time }
source-control-sign-in-starting = Pobieranie kodu z { $name }…
source-control-sign-in-in-browser = Zaloguj się do { $name } w przeglądarce, a następnie wróć tutaj.
source-control-sign-in-checking = Logowanie w { $name }…
source-control-sign-in-denied = { $name } zgłosił anulowanie logowania.
source-control-sign-in-too-late = Przekroczono czas logowania do { $name }.
source-control-sign-in-not-offered = { $name } nie obsługuje tej metody logowania.
source-control-site-unreachable = Nie można połączyć się z { $name }. Sprawdź połączenie.
source-control-site-asked-too-much = { $name } ogranicza liczbę żądań. HikariSub zaczeka przed ponowną próbą.
source-control-token-refused = { $name } odrzucił to logowanie.
source-control-try-again = Spróbuj ponownie
source-control-use-a-code = Użyj kodu
source-control-use-the-browser = Zaloguj się w przeglądarce
source-control-use-a-token = Użyj tokenu
source-control-token = Token
source-control-token-help-github = Utwórz token w ustawieniach deweloperskich. Klasyczne tokeny wymagają uprawnień repo, workflow i read:org. Tokeny szczegółowe wymagają odczytu i zapisu dla Contents, Pull requests i Actions oraz odczytu dla Commit statuses i Metadata.
source-control-token-help-gitlab = Utwórz osobisty token dostępu w preferencjach profilu z zakresem api.
source-control-token-help-forgejo = Utwórz token w Settings › Applications z uprawnieniami write:repository, write:issue, read:user i read:organization. Aby publikować nowe repozytoria, dodaj write:user lub write:organization.
source-control-stay-until-closed = Pozostań zalogowany do zamknięcia HikariSub
source-control-connect-title = Połącz serwis Git
source-control-connect = Połącz
source-control-host-address = Adres
source-control-look-up = Wyszukaj
source-control-looking-up = Wyszukiwanie…
source-control-host-is-known = { $name } jest już na liście.
source-control-host-not-recognised = Nie udało się wykryć typu serwera. Wybierz rodzaj serwisu i wpisz jego adres API.
source-control-host-kind = Rodzaj serwisu
source-control-host-api-url = Adres API
source-control-host-client-id = Client ID (opcjonalnie)
source-control-host-uses-app = Client ID: { $name }
source-control-client-id-help-github = Aby logować się kodem urządzenia, utwórz aplikację OAuth w ustawieniach deweloperskich z adresem zwrotnym { $name } i włączonym device flow (client secret nie jest potrzebny). Bez Client ID zaloguj się tokenem.
source-control-client-id-help-gitlab = Aby logować się przez przeglądarkę lub kodem urządzenia, dodaj aplikację w preferencjach profilu z adresem przekierowania { $name }, zakresem api i odznaczoną opcją Confidential (secret nie jest potrzebny). Bez Client ID zaloguj się tokenem.
source-control-client-id-help-forgejo = Aby logować się przez przeglądarkę, dodaj aplikację OAuth2 w Settings › Applications z adresem przekierowania { $name } i odznaczoną opcją Confidential client (secret nie jest potrzebny). Bez Client ID zaloguj się tokenem.
source-control-edit-host = Edytuj…
source-control-edit-host-title = Edytuj serwis Git
source-control-edit-host-save = Zapisz
source-control-signed-in-by-code = Kod urządzenia
source-control-signed-in-by-browser = Przeglądarka
source-control-signed-in-by-token = Token
source-control-signed-in-with-rights = { $method } · { $scopes }
source-control-clone-from = Z { $name }…
source-control-clone-pick = Klonuj jedno ze swoich repozytoriów
source-control-show-pull-requests-help = Pokazuje pull requesty repozytorium projektu
source-control-publish = Opublikuj w…
source-control-publish-title = Opublikuj repozytorium
source-control-publish-now = Opublikuj
source-control-publish-site = Serwis
source-control-publish-owner = Właściciel
source-control-publish-name = Nazwa
source-control-publish-about = Opis (opcjonalnie)
source-control-publish-private = Prywatne
source-control-publish-private-help = Widoczne tylko dla Ciebie i zaproszonych osób.
source-control-publish-private-shared-help = Widoczne dla członków organizacji lub grupy i zaproszonych osób.
source-control-publish-public-help = Widoczne dla wszystkich.
source-control-publish-sign-in-first = Zaloguj się do serwisu Git, w którym chcesz opublikować.
source-control-publish-by-hand = Utwórz puste repozytorium na stronie { $name } w przeglądarce, a następnie wklej tutaj jego adres URL.
source-control-publish-address = Adres
source-control-publishing = Publikowanie…
source-control-publish-failed = Nie udało się opublikować repozytorium
source-control-published = Repozytorium zostało opublikowane. Wypchnij wysyła tam nowe commity.
source-control-sign-in-at = Zaloguj się do { $name }
source-control-pr-no-remote = Opublikuj to repozytorium w serwisie Git, aby pracować z pull requestami.
source-control-pr-not-at-site = Zdalne źródło tego repozytorium nie znajduje się w serwisie Git, więc nie ma pull requestów.
source-control-pr-unknown-site = HikariSub nie rozpoznaje jeszcze { $name }.
source-control-pr-signed-out = Zaloguj się, aby zobaczyć tutaj pull requesty.
source-control-pr-show-more = Pokaż więcej
source-control-pr-open-at-site = Otwórz w przeglądarce
source-control-pr-copy-link = Kopiuj link
source-control-pr-verified = Zweryfikowany
source-control-pr-detail = { $author } · { $branch } → { $base } · { $age }
source-control-pr-approved = Zatwierdzony
source-control-pr-changes-requested = Zażądano zmian
source-control-pr-approvals = { $given } z { $needed } zatwierdzeń
source-control-pr-status = #{ $number } { $title }. { $state }
source-control-pr-asks-for-review = Poproszono o przegląd
source-control-checks-passed = Testy zaliczone
source-control-checks-failed = Testy nieudane
source-control-checks-running = Trwają testy
source-control-pr-create-title = Utwórz pull request
source-control-mr-create-title = Utwórz merge request
source-control-pr-create-now = Utwórz
source-control-pr-title = Tytuł
source-control-pr-description = Opis
source-control-pr-base = Baza
source-control-pr-as-draft = Szkic
source-control-pr-creating = Tworzenie pull requestu…
source-control-pr-pushes-and-asks = Wypycha { $branch } do { $from } i otwiera żądanie scalenia z { $to }.
source-control-pr-asks = Otwiera żądanie scalenia { $branch } z { $from } do { $to }.
source-control-pr-not-created = Nie udało się utworzyć pull requestu
source-control-pr-created = Utworzono pull request #{ $number }.
source-control-mr-created = Utworzono merge request !{ $number }.
source-control-options-notifications = Powiadomienia na pulpicie
source-control-options-notifications-help = Powiadamia, gdy ktoś poprosi o Twój przegląd lub gdy zakończą się testy na Twojej gałęzi.
source-control-options-grid = Lista napisów
source-control-options-row-marks = Oznacz zmienione linijki
source-control-options-row-marks-help = Oznacza linijki zmienione od ostatniego commita
source-control-options-line-history = Pokazuj, kto ostatnio zmienił linijkę
source-control-options-line-history-help = Najedź na numer wiersza, aby zobaczyć commit
source-control-pr-open = Otwórz pull request
source-control-mr-open = Otwórz merge request
source-control-pr-conversation = Dyskusja
source-control-pr-files = Pliki ({ $count })
source-control-pr-files-label = Zmienione pliki
source-control-pr-checks = Testy ({ $count })
source-control-pr-checks-label = Testy
source-control-pr-wants = { $author } chce scalić { $branch } do { $base }
source-control-pr-check-out = Przełącz na gałąź
source-control-pr-checked-out = Przełączono
source-control-pr-merge = Scal
source-control-pr-merge-methods = Inne sposoby scalania
source-control-pr-merge-commit = Commit scalający
source-control-pr-squash = Połącz w jeden commit i scal
source-control-pr-rebase = Rebase i scal
source-control-pr-merge-question = Scalić #{ $number } do { $base }?
source-control-pr-mark-ready = Oznacz jako gotowy do przeglądu
source-control-pr-to-draft = Zamień na szkic
source-control-pr-close = Zamknij…
source-control-pr-close-title = Zamknij pull request
source-control-pr-close-question = Zamknąć #{ $number } bez scalania?
source-control-pr-close-now = Zamknij
source-control-more = Więcej
source-control-pr-blocked-account = Twoje konto nie może tutaj scalać
source-control-pr-blocked-draft = Szkiców nie można scalać
source-control-pr-blocked-conflicts = Zawiera konflikty
source-control-pr-blocked-behind = Gałąź jest w tyle za gałęzią bazową
source-control-pr-blocked-approvals =
    { $count ->
        [one] Wymagane { $count } zatwierdzenie
        [few] Wymagane { $count } zatwierdzenia
       *[other] Wymaganych { $count } zatwierdzeń
    }
source-control-pr-blocked-approval = Wymagane zatwierdzenie
source-control-pr-blocked-threads = Najpierw rozwiąż otwarte wątki
source-control-pr-blocked-unknown = Sprawdzanie możliwości scalenia…
source-control-pr-blocked-rule = Zablokowano przez regułę repozytorium
source-control-pr-no-description = Brak opisu
source-control-pr-did-approve = { $author } zatwierdził(a)
source-control-pr-did-request-changes = { $author } zażądał(a) zmian
source-control-pr-did-review = { $author } przeprowadził(a) przegląd
source-control-pr-was-dismissed = Przegląd użytkownika { $author } został odrzucony
source-control-pr-write-comment = Napisz komentarz
source-control-pr-write-reply = Napisz odpowiedź
source-control-pr-comment = Skomentuj
source-control-pr-comment-here = Skomentuj tę linijkę
source-control-pr-approve = Zatwierdź
source-control-pr-request-changes = Zażądaj zmian
source-control-pr-review-summary = Podsumowanie przeglądu
source-control-pr-pending =
    { $count ->
        [one] Oczekujący przegląd · { $count } komentarz
        [few] Oczekujący przegląd · { $count } komentarze
       *[other] Oczekujący przegląd · { $count } komentarzy
    }
source-control-pr-submit = Wyślij przegląd
source-control-pr-submit-as = Wyślij jako…
source-control-pr-maybe-sent = Przekroczono czas odpowiedzi { $name }. Twoje zgłoszenie mogło zostać zapisane, więc sprawdź przed ponownym wysłaniem.
source-control-pr-new-commits = Pojawiły się nowe commity.
source-control-pr-default-branch = Domyślna gałąź
source-control-pr-new-commits-wait = Dostępne są nowe commity. Wyślij lub odrzuć oczekujące komentarze, aby je wczytać.
source-control-pr-show-new-commits = Pokaż je
source-control-pr-read-the-rest = Przeczytaj resztę w przeglądarce
source-control-pr-leave-title = Niewysłane komentarze
source-control-pr-leave-question = Twoje oczekujące komentarze nie zostały wysłane i zostaną utracone.
source-control-pr-leave-now = Odrzuć i zamknij
source-control-pr-resolved = Rozwiązany
source-control-pr-outdated = Nieaktualny
source-control-pr-comment-count =
    { $count ->
        [one] { $count } komentarz
        [few] { $count } komentarze
       *[other] { $count } komentarzy
    }
source-control-pr-thread-count =
    { $count ->
        [one] { $count } wątek
        [few] { $count } wątki
       *[other] { $count } wątków
    }
source-control-pr-reply = Odpowiedz
source-control-pr-resolve = Rozwiąż
source-control-pr-unresolve = Otwórz ponownie
source-control-pr-new-comment = Nowy komentarz
source-control-pr-pending-comment = Oczekujący komentarz
source-control-pr-draft-by-ai = Szkic · AI
source-control-pr-review-with-ai = Przejrzyj z AI
source-control-pr-ai-reviewing = Tworzenie szkicu przeglądu. Nic nie zostanie opublikowane, dopóki go nie wyślesz.
source-control-pr-stop-ai-review = Zatrzymaj
source-control-pr-ai-review-failed = Nie udało się napisać przeglądu
source-control-pr-ai-review-ready = Przegląd gotowy
source-control-pr-ai-no-review = Model nie zwrócił poprawnego przeglądu. Spróbuj ponownie.
source-control-pr-ai-read-a-part = Ten pull request jest duży, więc przejrzano tylko część różnic.
source-control-pr-add-to-review = Dodaj do przeglądu
source-control-pr-edit-comment = Edytuj
source-control-pr-remove-comment = Usuń
source-control-pr-suggested-change = Sugerowana zmiana
source-control-pr-took-seconds = { $seconds } s
source-control-pr-took-minutes = { $minutes } min { $seconds } s
source-control-pr-no-checks = Dla tego pull requestu nie uruchomiono żadnych testów.
source-control-pr-run-failed-again = Uruchom ponownie nieudane
source-control-pr-skipped = Pominięto
source-control-pr-open-log = Otwórz dziennik
source-control-pr-fetching = Pobieranie pull requestu…
source-control-pr-not-fetched = Nie udało się odczytać zmienionych plików
source-control-pr-reading-files = Odczytywanie zmienionych plików…
source-control-pr-trust-to-fetch = Zaufaj temu folderowi, aby pobrać zmienione pliki.
source-control-pr-try-again = Spróbuj ponownie
source-control-pr-apply-suggestion = Zastosuj sugestię
source-control-pr-open-to-apply = Otwórz plik, aby zastosować
source-control-pr-suggestion-applied = Zastosowano sugestię w { $name }. Zmiana nie jest jeszcze zapisana.
source-control-pr-suggestion-does-not-fit = Nie można zastosować tej sugestii: linijka uległa zmianie albo sugestia dodaje lub usuwa linijki.
source-control-open-review-thread = Otwórz wątek przeglądu
source-control-clone-url-invalid = Wpisz adres repozytorium https://, ssh:// lub git@
source-control-clone-your-github-repos = Twoje repozytoria GitHub
source-control-clone-filter-repos = Filtruj repozytoria…
source-control-clone-include-private = Uwzględnij prywatne repozytoria…
source-control-clone-connecting-github = Łączenie…
source-control-clone-cancel-connect = Anuluj
source-control-clone-loading-repos = Wczytywanie repozytoriów…
source-control-clone-no-repos = Nie znaleziono repozytoriów.
source-control-clone-no-matching-repos = Brak pasujących repozytoriów.
source-control-clone-private-badge = Prywatne
source-control-clone-refresh-repos = Odśwież
source-control-clone-retry = Ponów
source-control-github-clone-section = Klonowanie z GitHuba
source-control-github-clone-description = Połącz aplikację GitHub HikariSub Repository Reader tylko do odczytu (Contents: read, Metadata: read), aby przeglądać i klonować prywatne repozytoria GitHub. Commity, pobieranie i wypychanie pozostają w Kontroli wersji.
source-control-github-clone-connected = Prywatne repozytoria GitHub są połączone.
source-control-github-clone-not-connected = Dopóki nie połączysz prywatnych repozytoriów, widoczne są tylko publiczne repozytoria GitHub.
source-control-github-clone-connect = Połącz prywatne repozytoria…
source-control-github-clone-disconnect = Rozłącz
source-control-github-clone-open-browser = Otwórz przeglądarkę ponownie
