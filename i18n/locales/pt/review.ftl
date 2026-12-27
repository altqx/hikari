review-review = Revisão

review-line-24de805a = Linha

review-line-11b8d75f = Linha { $arg1 }

review-deleted-line = Linha excluída

review-new-line = Nova linha { $arg1 }

review-style = Estilo { $arg1 }

review-script-info = Informações do script { $arg1 }

review-deleted = Excluído

review-new = Novo

review-removed = Removido

review-text =
    { $count ->
        [0] { $arg1 }: 0
        [one] { $arg1 }: { $count }
       *[other] { $arg1 }: { $count }
    }

review-changed = Alterado, { $arg1 }

review-new-file = Novo arquivo, { $arg1 }

review-new-file-line-s =
    { $count ->
        [0] Novo arquivo, 0 linhas
        [one] Novo arquivo, { $count } linha
       *[other] Novo arquivo, { $count } linhas
    }

review-changed-lines = Alterado, +{ $arg1 } −{ $arg2 } linhas

review-re-view = Re&visão

review-show-in-review-panel = Mostrar no painel de revisão

review-ai-change-s-to-review =
    { $count ->
        [0] 0 alterações da IA para revisar
        [one] { $count } alteração da IA para revisar
       *[other] { $count } alterações da IA para revisar
    }

review-restore-checkpoint = Restaurar ponto de verificação

review-every-ai-change-from-this = Desfaz todas as alterações da IA a partir deste turno (incluindo as mantidas) em todas as abas afetadas, como uma única etapa no histórico por aba.

review-other-change-s =
    { $count ->
        [0] 0 outras alterações
        [one] { $count } outra alteração
       *[other] { $count } outras alterações
    }

review-line-s =
    { $count ->
        [0] 0 linhas
        [one] { $count } linha
       *[other] { $count } linhas
    }

review-also-undo-my-edits-to =
    { $count ->
        [0] Desfazer também minhas edições em 0 linhas alteradas depois da IA
        [one] Desfazer também minhas edições em { $count } linha alterada depois da IA
       *[other] Desfazer também minhas edições em { $count } linhas alteradas depois da IA
    }

review-your-other-edits-stay-undo = Suas outras edições permanecem intactas. Você pode desfazer esta ação para restaurar as alterações da IA.

review-restore = Restaurar

review-cancel = Cancelar

review-quit = Sair

review-keep-the-ai-s-file = Manter as alterações de arquivo feitas pela IA?

review-and-more =
    { $count ->
        [0] e mais 0
        [one] e mais { $count }
       *[other] e mais { $count }
    }

review-discard-all = Descartar tudo

review-some-files-weren-t-kept = Não foi possível manter alguns arquivos.

review-they-changed-on-disk-after = Eles mudaram no disco depois que a IA os gravou ou não puderam ser gravados. Continuam no painel de revisão.

review-the-file-couldn-t-be = Não foi possível gravar o arquivo.

review-it-stays-in-the-review = Ele continua na revisão. Verifique se a pasta existe e tem permissão de escrita e tente novamente.

review-project-files = Arquivos do projeto

review-file-s =
    { $count ->
        [0] 0 arquivos
        [one] { $count } arquivo
       *[other] { $count } arquivos
    }

review-also-put-back-file-s =
    { $count ->
        [0] Restaurar também 0 arquivos alterados no disco depois de mantidos
        [one] Restaurar também { $count } arquivo alterado no disco depois de mantido
       *[other] Restaurar também { $count } arquivos alterados no disco depois de mantidos
    }

review-keep-ai-change = Manter alteração da IA

review-undo-ai-change = Desfazer alteração da IA

review-next-ai-change = Próxima alteração da IA

review-previous-ai-change = Alteração da IA anterior

review-keep-all = Manter tudo

review-undo-all = Desfazer tudo

review-before-turn = Antes do turno { $arg1 }

review-ai-change = Alteração da IA

review-changed-by = Alterado por { $arg1 }

review-undo = Desfazer

review-keep = Manter

review-of = { $arg1 } de { $arg2 }

review-the-ai-added-this-line = A IA adicionou esta linha.

review-you-changed-this-line-after = Você editou esta linha depois da IA. Desfazer restaura a versão anterior à IA e descarta sua edição.

review-undo-anyway = Desfazer mesmo assim

review-change-s-to-review =
    { $count ->
        [0] 0 alterações para revisar
        [one] { $count } alteração para revisar
       *[other] { $count } alterações para revisar
    }

review-nothing-to-review = Nada para revisar

review-turn = Turno { $arg1 }

review-sub-agent = Subagente { $arg1 }

review-by = Por { $arg1 }

review-you-changed-line-s-after =
    { $count ->
        [0] Você editou 0 linhas depois desta alteração da IA. Desfazer restaura a versão anterior à IA e descarta suas edições.
        [one] Você editou { $count } linha depois desta alteração da IA. Desfazer restaura a versão anterior à IA e descarta sua edição.
       *[other] Você editou { $count } linhas depois desta alteração da IA. Desfazer restaura a versão anterior à IA e descarta suas edições.
    }

review-all-kept-or-undone = Tudo mantido ou desfeito

review-you-edited-it-since = editado depois

review-you-changed-it-after-this = Você editou isto depois da alteração da IA. Desfazer restaura a versão anterior e descarta sua edição.

review-changed-on-disk-since = { $arg1 } · alterado no disco

review-the-file-changed-on-disk = Este arquivo mudou no disco depois que a IA o gravou. Manter vai sobrescrevê-lo com a versão da IA.

review-keep-anyway = Manter mesmo assim

review-not-a-text-file-or = Não é um arquivo de texto, ou é grande demais para comparar.

review-you-edited-some-of-these = Você editou algumas destas linhas depois da IA. Escolha se quer manter suas edições ou desfazê-las também.

review-undo-all-anyway = Desfazer tudo mesmo assim

review-leave-my-edits = Manter minhas edições

review-changes-the-ai-makes-to = As alterações feitas pela IA nesta aba aparecem aqui até você mantê-las ou desfazê-las.

review-also-to-review = Também para revisar

review-change-s =
    { $count ->
        [0] 0 alterações
        [one] { $count } alteração
       *[other] { $count } alterações
    }

review-go-to-tab = Ir para a aba

review-show-the-review-panel = Mostrar o painel de revisão

review-sub-agents = Subagentes: { $arg1 }

review-keeps-or-undoes-the-ai = Mantém ou desfaz as alterações da IA

review-keeps-the-ai-s-change = Mantém a alteração da IA nesta linha

review-undoes-the-ai-s-change = Desfaz a alteração da IA nesta linha

review-goes-to-the-next-line = Vai para a próxima linha com uma alteração da IA

review-goes-to-the-previous-line = Vai para a linha anterior com uma alteração da IA

review-keeps-every-waiting-ai-change = Mantém todas as alterações pendentes da IA

review-undoes-every-waiting-ai-change = Desfaz todas as alterações pendentes da IA

review-shows-the-review-panel = Mostra o painel de revisão
