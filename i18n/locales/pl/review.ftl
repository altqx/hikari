review-text =
    { $count ->
        [one] { $arg1 }: { $count }
        [few] { $arg1 }: { $count }
       *[other] { $arg1 }: { $count }
    }

review-restore-checkpoint = Przywróć punkt kontrolny

review-sub-agent = Podagent { $arg1 }

review-you-changed-line-s-after =
    { $count ->
        [one] Po tej zmianie edytowano { $count } linijkę. Cofnięcie przywróci całą zmianę do stanu sprzed AI i usunie Twoje poprawki.
        [few] Po tej zmianie edytowano { $count } linijki. Cofnięcie przywróci całą zmianę do stanu sprzed AI i usunie Twoje poprawki.
       *[other] Po tej zmianie edytowano { $count } linijek. Cofnięcie przywróci całą zmianę do stanu sprzed AI i usunie Twoje poprawki.
    }

review-sub-agents = Podagenci: { $arg1 }

review-keeps-or-undoes-the-ai = Zachowuje lub cofa zmiany AI

review-keeps-the-ai-s-change = Zachowuje zmianę AI w tej linijce

review-undoes-the-ai-s-change = Cofa zmianę AI w tej linijce

review-goes-to-the-next-line = Przechodzi do następnej linijki ze zmianą AI

review-goes-to-the-previous-line = Przechodzi do poprzedniej linijki ze zmianą AI

review-keeps-every-waiting-ai-change = Zachowuje wszystkie oczekujące zmiany AI

review-undoes-every-waiting-ai-change = Cofa wszystkie oczekujące zmiany AI

review-shows-the-review-panel = Pokazuje panel Przegląd
