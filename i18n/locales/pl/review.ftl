review-review = Przegląd

review-line-24de805a = Linijka

review-line-11b8d75f = Linijka { $arg1 }

review-deleted-line = Usunięta linijka

review-new-line = Nowa linijka { $arg1 }

review-style = Styl { $arg1 }

review-script-info = Informacje o skrypcie { $arg1 }

review-deleted = Usunięta

review-new = Nowa

review-removed = Usunięto

review-text =
    { $count ->
        [one] { $arg1 }: { $count }
        [few] { $arg1 }: { $count }
       *[other] { $arg1 }: { $count }
    }

review-changed = Zmieniono, { $arg1 }

review-new-file = Nowy plik, { $arg1 }

review-new-file-line-s =
    { $count ->
        [one] Nowy plik, { $count } linijka
        [few] Nowy plik, { $count } linijki
       *[other] Nowy plik, { $count } linijek
    }

review-changed-lines = Zmieniono, +{ $arg1 } −{ $arg2 } lin.

review-re-view = Prze&gląd

review-show-in-review-panel = Pokaż w panelu Przegląd

review-ai-change-s-to-review =
    { $count ->
        [one] { $count } zmiana AI do przejrzenia
        [few] { $count } zmiany AI do przejrzenia
       *[other] { $count } zmian AI do przejrzenia
    }

review-restore-checkpoint = Przywróć punkt kontrolny

review-every-ai-change-from-this = Cofa wszystkie zmiany AI od tej tury (w tym zachowane) na każdej zmienionej zakładce jako jeden krok historii na zakładkę.

review-other-change-s =
    { $count ->
        [one] { $count } inna zmiana
        [few] { $count } inne zmiany
       *[other] { $count } innych zmian
    }

review-line-s =
    { $count ->
        [one] { $count } linijka
        [few] { $count } linijki
       *[other] { $count } linijek
    }

review-also-undo-my-edits-to =
    { $count ->
        [one] Cofnij też moje poprawki w { $count } linijce zmienionej po AI
        [few] Cofnij też moje poprawki w { $count } linijkach zmienionych po AI
       *[other] Cofnij też moje poprawki w { $count } linijkach zmienionych po AI
    }

review-your-other-edits-stay-undo = Twoje pozostałe poprawki pozostaną nietknięte. Możesz to cofnąć, aby przywrócić zmiany AI.

review-restore = Przywróć

review-cancel = Anuluj

review-quit = Zakończ

review-keep-the-ai-s-file = Zachować zmiany AI w plikach?

review-and-more =
    { $count ->
        [one] i jeszcze { $count }
        [few] i jeszcze { $count }
       *[other] i jeszcze { $count }
    }

review-discard-all = Odrzuć wszystkie

review-some-files-weren-t-kept = Nie udało się zachować niektórych plików.

review-they-changed-on-disk-after = Zmieniły się na dysku po zapisaniu przez AI albo nie dało się ich zapisać. Pozostają w panelu Przegląd.

review-the-file-couldn-t-be = Nie udało się zapisać pliku.

review-it-stays-in-the-review = Pozostaje w przeglądzie. Sprawdź, czy folder istnieje i ma uprawnienia do zapisu, a następnie spróbuj ponownie.

review-project-files = Pliki projektu

review-file-s =
    { $count ->
        [one] { $count } plik
        [few] { $count } pliki
       *[other] { $count } plików
    }

review-also-put-back-file-s =
    { $count ->
        [one] Przywróć też { $count } plik zmieniony na dysku po zachowaniu
        [few] Przywróć też { $count } pliki zmienione na dysku po zachowaniu
       *[other] Przywróć też { $count } plików zmienionych na dysku po zachowaniu
    }

review-keep-ai-change = Zachowaj zmianę AI

review-undo-ai-change = Cofnij zmianę AI

review-next-ai-change = Następna zmiana AI

review-previous-ai-change = Poprzednia zmiana AI

review-keep-all = Zachowaj wszystkie

review-undo-all = Cofnij wszystkie

review-before-turn = Przed turą { $arg1 }

review-ai-change = Zmiana AI

review-changed-by = Zmienione przez: { $arg1 }

review-undo = Cofnij

review-keep = Zachowaj

review-of = { $arg1 } z { $arg2 }

review-the-ai-added-this-line = AI dodało tę linijkę.

review-you-changed-this-line-after = Edytowano tę linijkę po zmianie AI. Cofnięcie przywróci wersję sprzed AI i usunie Twoje poprawki.

review-undo-anyway = Cofnij mimo to

review-change-s-to-review =
    { $count ->
        [one] { $count } zmiana do przejrzenia
        [few] { $count } zmiany do przejrzenia
       *[other] { $count } zmian do przejrzenia
    }

review-nothing-to-review = Brak zmian do przejrzenia

review-turn = Tura { $arg1 }

review-sub-agent = Podagent { $arg1 }

review-by = Przez: { $arg1 }

review-you-changed-line-s-after =
    { $count ->
        [one] Po tej zmianie AI edytowano { $count } linijkę. Cofnięcie przywróci wersję sprzed AI i usunie Twoją poprawkę.
        [few] Po tej zmianie AI edytowano { $count } linijki. Cofnięcie przywróci wersję sprzed AI i usunie Twoje poprawki.
       *[other] Po tej zmianie AI edytowano { $count } linijek. Cofnięcie przywróci wersję sprzed AI i usunie Twoje poprawki.
    }

review-all-kept-or-undone = Wszystkie zachowane lub cofnięte

review-you-edited-it-since = edytowano później

review-you-changed-it-after-this = Edytowano to po zmianie AI. Cofnięcie przywróci wcześniejszą wersję i usunie Twoją poprawkę.

review-changed-on-disk-since = { $arg1 } · zmieniono na dysku

review-the-file-changed-on-disk = Ten plik zmienił się na dysku po zapisaniu przez AI. Zachowanie nadpisze go wersją AI.

review-keep-anyway = Zachowaj mimo to

review-not-a-text-file-or = Nie jest plikiem tekstowym albo jest zbyt duży do porównania.

review-you-edited-some-of-these = Część z tych linijek edytowano po zmianie AI. Wybierz, czy zachować swoje poprawki, czy je również cofnąć.

review-undo-all-anyway = Cofnij wszystkie mimo to

review-leave-my-edits = Zostaw moje poprawki

review-changes-the-ai-makes-to = Zmiany wprowadzane przez AI na tej zakładce pojawiają się tutaj, dopóki ich nie zachowasz lub nie cofniesz.

review-also-to-review = Również do przejrzenia

review-change-s =
    { $count ->
        [one] { $count } zmiana
        [few] { $count } zmiany
       *[other] { $count } zmian
    }

review-go-to-tab = Przejdź do zakładki

review-show-the-review-panel = Pokaż panel Przegląd

review-sub-agents = Podagenci: { $arg1 }

review-keeps-or-undoes-the-ai = Zachowuje lub cofa zmiany AI

review-keeps-the-ai-s-change = Zachowuje zmianę AI w tej linijce

review-undoes-the-ai-s-change = Cofa zmianę AI w tej linijce

review-goes-to-the-next-line = Przechodzi do następnej linijki ze zmianą AI

review-goes-to-the-previous-line = Przechodzi do poprzedniej linijki ze zmianą AI

review-keeps-every-waiting-ai-change = Zachowuje wszystkie oczekujące zmiany AI

review-undoes-every-waiting-ai-change = Cofa wszystkie oczekujące zmiany AI

review-shows-the-review-panel = Pokazuje panel Przegląd
