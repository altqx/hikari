source-control-panel-title = Controle de versão
source-control-pull-requests-title = Pull requests
source-control-start-repository = Iniciar repositório
source-control-clone-repository = Clonar repositório…
source-control-switch-branch = Trocar de branch…
source-control-clone-help = Copia um repositório de um servidor Git e o abre como projeto
source-control-show-help = Mostra arquivos alterados, commits e branches do projeto
source-control-pull = Pull
source-control-push = Push
source-control-commit = Commit
source-control-commit-all = Commit de tudo
source-control-merge-conflicts = Conflitos de merge
source-control-staged-changes = Alterações em stage
source-control-changes = Alterações
source-control-branches = Branches
source-control-stashes = Stashes
source-control-stage-all = Preparar tudo
source-control-unstage-all = Remover tudo do stage
source-control-discard-all = Descartar tudo…
source-control-pr-filter-placeholder = Filtrar por título, autor ou #
source-control-pr-this-branch = Esta branch
source-control-pr-waiting-review = Aguardando sua revisão
source-control-pr-yours = Seus
source-control-pr-all-open = Todos os abertos
source-control-pr-create = Criar pull request…
source-control-pr-publish-and-create = Publicar branch e criar pull request…
source-control-mr-create = Criar merge request…
source-control-mr-publish-and-create = Publicar branch e criar merge request…
source-control-sign-in = Entrar
source-control-connect-host = Conectar este serviço…
source-control-changes-lines = Linhas
source-control-changes-raw = Texto bruto
source-control-merge-finish = Concluir
source-control-merge-take-yours = Usar a sua
source-control-merge-take-theirs = Usar a deles
source-control-merge-take-both = Usar ambas
source-control-merge-base = Base
source-control-merge-yours = Sua
source-control-merge-theirs = Deles
source-control-merge-conflicts-only = Conflitos
source-control-merge-all-changes = Todas as alterações
source-control-commit-disabled-conflicts = Resolva os conflitos de merge primeiro
source-control-commit-disabled-no-message = Digite uma mensagem de commit
source-control-commit-disabled-no-changes = Nenhuma alteração para commit
source-control-switch-branch-tooltip = Trocar de branch ({ $branch })
source-control-changes-tab-title = { $file } · Alterações
source-control-merge-tab-title = { $file } · Merge
source-control-pr-state-open = Aberto
source-control-pr-state-draft = Rascunho
source-control-pr-state-merged = Mesclado
source-control-pr-state-closed = Fechado
source-control-merge-all-resolved = Todos os conflitos resolvidos
source-control-merge-conflicts-left =
    { $count ->
        [0] 0 conflitos restantes
        [one] { $count } conflito restante
       *[other] { $count } conflitos restantes
    }
source-control-merged-alone =
    { $count ->
        [0] 0 alterações mescladas automaticamente
        [one] { $count } alteração mesclada automaticamente
       *[other] { $count } alterações mescladas automaticamente
    }
source-control-merge-conflict-number = Conflito { $number } de { $count }
source-control-made-from-line = Linha gerada, criada a partir da linha { $number }
source-control-previous-conflict = Conflito anterior
source-control-next-conflict = Próximo conflito
source-control-resolve-conflicts = Resolver conflitos
source-control-merge-edit = Editar…
source-control-merge-edit-label = Texto mesclado
source-control-merge-use-text = Usar este texto
source-control-merge-stop-editing = Cancelar
source-control-merge-bad-text = Este texto não segue o formato esperado aqui. Mantenha a estrutura original da linha.
source-control-merge-open-as-text = Abrir como texto
source-control-merge-stashed = Alterações no stash
source-control-merge-no-conflicts = Tudo foi mesclado automaticamente. Clique em Concluir para gravar e colocar o arquivo em stage.
source-control-merge-same-as-yours = Mesmo resultado que o seu
source-control-merge-file-rewritten = O arquivo mudou desde que esta aba foi aberta. Concluir vai sobrescrevê-lo.
source-control-merge-file-deleted = Um dos lados excluiu este arquivo. Marque como resolvido para mantê-lo excluído.
source-control-merge-cannot-open = Não foi possível abrir o merge
source-control-merge-finish-failed = Não foi possível concluir o merge
source-control-merge-unsaved = Este arquivo tem alterações não salvas em outra aba. Salve ou desfaça primeiro.
source-control-leave-merge-title = Fechar o merge
source-control-leave-merge-question = Fechar esta aba? As resoluções de conflito serão perdidas.
source-control-leave-merge-now = Fechar
source-control-merge-removed = (removido)
source-control-merge-absent = (ausente)
source-control-merge-resolved-yours = Resolvido: sua versão
source-control-merge-resolved-theirs = Resolvido: versão deles
source-control-merge-resolved-both = Resolvido: ambas
source-control-merge-resolved-edited = Resolvido: editado
source-control-merge-unresolved = Não resolvido
source-control-no-repository = Abra uma pasta ou um arquivo dentro de um repositório Git para ver as alterações
source-control-folder-has-no-repository = Esta pasta ainda não faz parte de um repositório Git
source-control-open-folder = Abrir pasta…
source-control-wide-repository = Os arquivos aqui pertencem ao repositório { $name }
source-control-wide-repository-detail = Este repositório abrange a pasta pessoal ou uma unidade inteira, então o HikariSub não o abre automaticamente.
source-control-open-repository = Abrir este repositório
source-control-repository = Repositório
source-control-cannot-read = O Git não conseguiu ler este repositório
source-control-cannot-watch = Alterações feitas por outros programas não aparecerão automaticamente
source-control-refresh = Atualizar
source-control-git-missing = O Git não está instalado
source-control-git-missing-detail = O controle de versão precisa do Git { $name } ou mais recente.
source-control-git-too-old = O Git { $version } é antigo demais: o HikariSub precisa da versão { $needed } ou mais recente
source-control-install-git = Como instalar o Git
source-control-choose-git = Escolher git…
source-control-check-again = Verificar novamente
source-control-cancel = Cancelar
source-control-and-more = … e mais { $count }

source-control-untrusted-banner = Confie em { $name } para fazer commit, pull e push
source-control-trust-first = Confie nesta pasta primeiro
source-control-needs-repository = Abra um arquivo ou pasta em um repositório Git primeiro
source-control-publish-git-is-busy = O Git está ocupado neste repositório. Aguarde ele terminar.
source-control-publish-needs-commit = Faça um commit inicial antes de publicar
source-control-publish-needs-branch = Troque para uma branch primeiro
source-control-publish-has-remote = Este repositório já tem um remoto. O push envia seus commits para lá.
source-control-trust-to-commit = Confie nesta pasta para fazer commit
source-control-merge-in-progress =
    { $conflicts ->
        [0] Mesclando { $name } em { $into }: faça commit para concluir
        [one] Mesclando { $name } em { $into }: { $conflicts } arquivo com conflitos
       *[other] Mesclando { $name } em { $into }: { $conflicts } arquivos com conflitos
    }
source-control-unnamed-merge-in-progress =
    { $conflicts ->
        [0] Mesclando em { $into }: faça commit para concluir
        [one] Mesclando em { $into }: { $conflicts } arquivo com conflitos
       *[other] Mesclando em { $into }: { $conflicts } arquivos com conflitos
    }
source-control-rebase-in-progress =
    { $conflicts ->
        [0] Fazendo rebase de { $name }: continue para concluir
        [one] Fazendo rebase de { $name }: { $conflicts } arquivo com conflitos
       *[other] Fazendo rebase de { $name }: { $conflicts } arquivos com conflitos
    }
source-control-abort-merge = Abortar merge…
source-control-abort-rebase = Abortar rebase…

source-control-message = Mensagem de commit
source-control-write-message = Escrever mensagem de commit
source-control-stop-writing-message = Parar de escrever a mensagem
source-control-writing-message = Lendo as alterações…
source-control-write-message-failed = Não foi possível escrever a mensagem
source-control-message-all-kept = Nada foi enviado porque todos os arquivos alterados estão ocultos para a IA.
source-control-message-files-kept =
    { $count ->
        [0] 0 arquivos ocultos para a IA
        [one] { $count } arquivo oculto para a IA
       *[other] { $count } arquivos ocultos para a IA
    }
source-control-ai-said-nothing = O modelo retornou uma resposta vazia. Tente novamente.
source-control-ai-no-answer = Nenhuma resposta recebida. Tente novamente.
source-control-message-placeholder = Mensagem ({ $key } para commit em { $branch })
source-control-commit-and-push = Commit e push
source-control-continue-rebase = Continuar rebase
source-control-more-ways-to-commit = Mais formas de commit
source-control-only-media = Preparar tudo ignora arquivos de vídeo e áudio. Coloque-os em stage individualmente para incluí-los no commit.
source-control-left-out = Ignorado por "Preparar tudo"
source-control-nothing-staged-now = Nada em stage para commit
source-control-amend = Emendar o último commit
source-control-undo-commit = Desfazer o último commit

source-control-remote-branches = Branches remotas
source-control-tags = Tags
source-control-modified = modificado
source-control-added = adicionado
source-control-new = novo
source-control-deleted = excluído
source-control-renamed = renomeado
source-control-in-conflict = em conflito
source-control-upstream-gone = remoto excluído
source-control-just-now = Agora mesmo
source-control-minutes-ago =
    { $count ->
        [0] há 0 minutos
        [one] há { $count } minuto
       *[other] há { $count } minutos
    }
source-control-hours-ago =
    { $count ->
        [0] há 0 horas
        [one] há { $count } hora
       *[other] há { $count } horas
    }
source-control-days-ago =
    { $count ->
        [0] há 0 dias
        [one] há { $count } dia
       *[other] há { $count } dias
    }

source-control-open-changes = Abrir alterações
source-control-open-file = Abrir arquivo
source-control-stage = Preparar
source-control-unstage = Remover do stage
source-control-mark-resolved = Marcar como resolvido
source-control-discard-ellipsis = Descartar…
source-control-add-to-gitignore = Adicionar ao .gitignore
source-control-copy-path = Copiar caminho
source-control-show-in-folder = Mostrar na pasta
source-control-show-in-explorer = Mostrar no explorador
source-control-settings = Configurações…
source-control-switch-to = Alternar para
source-control-new-branch = Nova branch…
source-control-new-branch-from-here = Nova branch a partir daqui…
source-control-merge-into-current = Mesclar na branch atual
source-control-rename-branch = Renomear…
source-control-delete-branch = Excluir…
source-control-stash = Stash
source-control-stash-changes = Fazer stash das alterações
source-control-stash-staged = Fazer stash das alterações em stage
source-control-stash-apply-latest = Aplicar o mais recente
source-control-stash-pop-latest = Aplicar e remover o mais recente
source-control-stash-apply = Aplicar
source-control-stash-pop = Aplicar e remover
source-control-stash-drop = Descartar…
source-control-stash-show = Mostrar alterações
source-control-stash-show-failed = Não foi possível ler o stash

source-control-fetching = Buscando…
source-control-pulling = Fazendo pull…
source-control-pushing = Fazendo push…
source-control-staging = Preparando…
source-control-thread-changes = A IA está alterando o repositório…
source-control-plugin-changes = Um plugin está alterando o repositório…
source-control-unstaging = Removendo do stage…
source-control-discarding = Descartando…
source-control-committing = Fazendo commit…
source-control-undoing-commit = Desfazendo o último commit…
source-control-rebasing = Fazendo rebase…
source-control-switching = Trocando de branch…
source-control-renaming = Renomeando…
source-control-deleting = Excluindo…
source-control-merging = Fazendo merge…
source-control-going-back = Voltando…
source-control-aborting = Abortando…
source-control-stashing = Criando stash…
source-control-applying-stash = Aplicando o stash…

source-control-fetch-failed = Não foi possível fazer fetch
source-control-pull-failed = Pull interrompido
source-control-push-failed = Não foi possível fazer push
source-control-clone-failed = Não foi possível clonar o repositório
source-control-stage-failed = Não foi possível colocar em stage
source-control-unstage-failed = Não foi possível remover do stage
source-control-ignore-failed = Não foi possível adicionar ao .gitignore
source-control-discard-failed = Não foi possível descartar as alterações
source-control-commit-failed = Não foi possível fazer commit
source-control-undo-commit-failed = Não foi possível desfazer o último commit
source-control-rebase-failed = Rebase interrompido
source-control-switch-failed = Não foi possível trocar de branch
source-control-create-branch-failed = Não foi possível criar a branch
source-control-rename-branch-failed = Não foi possível renomear a branch
source-control-delete-branch-failed = Não foi possível excluir a branch
source-control-merge-failed = Merge interrompido
source-control-go-back-failed = Não foi possível voltar
source-control-moved-since = A branch ou o que está em stage mudou desde então, portanto nada foi desfeito.
source-control-abort-failed = Não foi possível abortar
source-control-stash-failed = Não foi possível criar o stash
source-control-apply-stash-failed = Não foi possível aplicar todo o stash
source-control-drop-stash-failed = Não foi possível descartar o stash
source-control-save-failed = Não foi possível salvar um documento
source-control-start-failed = Não foi possível iniciar o repositório
source-control-has-conflicts = Alguns arquivos têm conflitos. Resolva-os em Conflitos de merge.
source-control-took-too-long = O Git demorou demais e foi interrompido
source-control-git-was-busy = Outro comando do Git estava usando este repositório. Tente novamente.
source-control-not-staged-again = Suas alterações voltaram, mas os arquivos que estavam em stage agora saíram do stage.
source-control-loose-commits-title = Manter esses commits?
source-control-loose-commits-question =
    { $count ->
        [0] 0 commits estão fora de qualquer branch.
        [one] { $count } commit não está em nenhuma branch. Se você sair daqui, ele não aparecerá mais.
       *[other] { $count } commits não estão em nenhuma branch. Se você sair daqui, eles não aparecerão mais.
    }
source-control-loose-commits-leave = Sair sem eles
source-control-unmerged-title = Marcar como resolvido?
source-control-unmerged-question = { $name } ainda parece não mesclado: contém marcadores de conflito do Git ou alterações de apenas um lado.
source-control-unmerged-anyway = Marcar como resolvido mesmo assim
source-control-still-stashed = Não foi possível restaurar suas alterações nesta branch. Elas estão seguras no stash mais recente.
source-control-stash-message = HikariSub: alterações em stash
source-control-stash-left-behind = Suas alterações continuam no stash mais recente. Aplique e remova o stash para restaurá-las.

source-control-discard-title = Descartar alterações
source-control-discard = Descartar
source-control-discard-question =
    { $count ->
        [0] Descartar alterações em 0 arquivos?
        [one] Descartar alterações em { $count } arquivo? Não é possível desfazer. Um arquivo novo vai para a lixeira.
       *[other] Descartar alterações em { $count } arquivos? Não é possível desfazer. Arquivos novos vão para a lixeira.
    }
source-control-abort-merge-title = Abortar o merge
source-control-abort-merge-question = Abortar o merge? Os arquivos voltam ao estado anterior e os conflitos resolvidos serão perdidos.
source-control-abort-merge-now = Abortar merge
source-control-abort-rebase-title = Abortar o rebase
source-control-abort-rebase-question = Abortar o rebase? A branch volta ao estado anterior e os conflitos resolvidos serão perdidos.
source-control-abort-rebase-now = Abortar rebase
source-control-drop-stash-title = Descartar o stash
source-control-drop-stash-question = Descartar "{ $name }"? As alterações dele serão perdidas.
source-control-drop-stash-now = Descartar
source-control-delete-branch-title = Excluir a branch
source-control-delete-branch-question = Excluir a branch local { $name }?
source-control-delete-branch-now = Excluir
source-control-delete-unmerged-question = { $name } tem commits não mesclados. Excluir mesmo assim? Esses commits podem ser perdidos.
source-control-delete-anyway = Excluir mesmo assim
source-control-undo-commit-title = Desfazer o último commit
source-control-undo-commit-question = Desfazer o último commit? As alterações dele permanecem em stage.
source-control-undo-commit-joins-staged = Elas ficarão em stage junto com o que você já colocou em stage.
source-control-commit-undone-title = Último commit desfeito
source-control-commit-undone = As alterações dele estão em stage. O Git ainda guarda o commit como { $commit }.
source-control-undo-commit-now = Desfazer o commit
source-control-amend-title = Emendar o último commit
source-control-amend-anyway = Emendar mesmo assim
source-control-commit-is-published = O último commit já foi enviado para { $name }. Emendá-lo exige um force push.
source-control-committer-title = Quem está fazendo o commit?
source-control-committer-about = O Git precisa de um nome e um endereço de e-mail. Eles ficam registrados em cada commit e visíveis para qualquer pessoa com acesso ao repositório.
source-control-committer-name = Nome
source-control-committer-email = E-mail
source-control-committer-go = Salvar e continuar
source-control-no-committer = O Git precisa do seu nome e e-mail. Faça um commit aqui uma vez para defini-los.
source-control-merge-title = Merge
source-control-merge-question = Mesclar { $name } em { $into }?
source-control-merge-over-changes = Você tem alterações sem commit. Se o merge parar em conflitos, abortá-lo pode não trazer todas de volta.
source-control-merged = { $name } foi mesclado em { $into }, que antes estava em { $commit }.
source-control-merge-nothing-new = { $name } não tem nada de novo para { $into }.
source-control-merge-now = Mesclar
source-control-lock-title = Repositório bloqueado
source-control-lock-question = O Git deixou um arquivo de bloqueio em { $name }, provavelmente de um comando interrompido. O HikariSub não está executando o Git lá agora. Se o Git estiver rodando em outro aplicativo ou terminal, espere terminar. Caso contrário, remova o bloqueio para continuar. Seus arquivos não serão alterados.
source-control-lock-remove = Remover bloqueio
source-control-lock-removed = Bloqueio removido. Tente novamente.
source-control-lock-not-removed = Não foi possível remover o bloqueio. Algum processo ainda pode estar usando-o.
source-control-large-files-title = Arquivos grandes
source-control-large-file = { $name } tem { $size }
source-control-large-files-why = Arquivos grandes deixam o repositório lento para todos.
source-control-track-with-lfs = Rastrear com Git LFS
source-control-commit-anyway = Fazer commit mesmo assim
source-control-unsaved-title = Alterações não salvas
source-control-unsaved-question =
    { $count ->
        [0] 0 documentos abertos têm alterações não salvas. O Git enxerga apenas arquivos salvos.
        [one] { $count } documento aberto tem alterações não salvas. O Git enxerga apenas arquivos salvos.
       *[other] { $count } documentos abertos têm alterações não salvas. O Git enxerga apenas arquivos salvos.
    }
source-control-save-and-continue = Salvar e continuar
source-control-stash-and-continue = Criar stash e continuar
source-control-start-title = Iniciar repositório
source-control-start-about = O Git manterá o histórico desta pasta. Um .gitignore mantém estes arquivos fora dele:
source-control-start-now = Iniciar
source-control-start-without-gitignore = Iniciar sem .gitignore
source-control-new-branch-title = Nova branch
source-control-rename-branch-title = Renomear a branch
source-control-branch-name = Nome da branch
source-control-branch-name-not-allowed = Nome de branch Git inválido. Evite espaços e caracteres como ~ ^ : ? * [
source-control-branch-name-taken = Já existe uma branch chamada { $name }

source-control-fetch = Fetch
source-control-pull-rebase = Pull (rebase)
source-control-publish-branch = Publicar branch
source-control-pull-first = A branch remota tem commits mais recentes. Faça pull primeiro.
source-control-no-push-remote = O Git não sabe para qual remoto enviar. Envie esta branch uma vez no terminal com: git push -u <remote> <branch>
source-control-pushed-to-unknown-site = Enviado para { $name }. Para ver os pull requests aqui, escolha "Conectar este serviço…" no painel Pull requests.
source-control-sign-in-first = Fazer push para { $name } requer login.
source-control-use-password = Usar senha ou token
source-control-rejected-title = Push recusado
source-control-rejected-question = { $name } tem commits mais recentes. Faça pull primeiro e tente o push novamente.
source-control-pull-and-push = Pull e depois push
source-control-force-push = Force push (with lease)…
source-control-force-push-title = Force push
source-control-force-push-question = Substituir { $name } pela sua branch? Commits que só existem no remoto serão perdidos. Se alguém enviou commits mais recentes que você ainda não buscou, o push é cancelado.
source-control-force-push-now = Force push

source-control-sign-in-to = O Git precisa entrar em { $name }
source-control-sign-in-as = O Git precisa da senha ou token de { $user } em { $name }
source-control-sign-in-not-encrypted = Esta conexão não é criptografada. Outras pessoas na rede podem ler sua senha.
source-control-user-name = Nome de usuário
source-control-password-or-token = Senha ou token
source-control-password = Senha
source-control-ssh-password-for = O SSH precisa da senha de { $name }
source-control-passphrase-for = O SSH precisa da frase secreta da chave { $name }
source-control-git-asks = O Git pergunta: { $name }
source-control-touch-key = Toque na sua chave de segurança para continuar
source-control-new-host-title = Servidor desconhecido
source-control-new-host-question = Primeira conexão SSH com { $name }. Confie somente se esta chave coincidir com a impressão digital informada pelo responsável do servidor:
source-control-trust-host = Confiar neste servidor
source-control-no-password-store = O gerenciador de senhas do sistema não está disponível
source-control-not-signed-in = Não conectado, ou o serviço recusou suas credenciais
source-control-server-not-trusted = O SSH não confia na chave do servidor. Veja os detalhes para mais informações.

source-control-clone-title = Clonar repositório
source-control-clone-now = Clonar
source-control-clone-address = Endereço
source-control-clone-parent = Pasta de destino
source-control-clone-choose = Escolher…
source-control-clone-name = Nome da nova pasta
source-control-clone-trust = Confiar nesta pasta
source-control-clone-name-not-allowed = Este nome não pode ser usado para uma pasta
source-control-clone-name-taken = Já existe um arquivo ou pasta com esse nome ali
source-control-clone-connecting = Conectando…
source-control-clone-downloading = Baixando…
source-control-clone-unpacking = Descompactando…
source-control-clone-writing = Gravando os arquivos…

source-control-ahead-and-behind = { $ahead } para push, { $behind } para pull
source-control-options-git = Git
source-control-options-git-path = Programa Git
source-control-options-git-path-help = Deixe em branco para usar a instalação do Git do sistema
source-control-options-git-at = Git { $version } · { $path }
source-control-options-git-bundled = Git { $version } · incluído no HikariSub
source-control-options-fetching = Busca automática
source-control-options-fetch = Buscar automaticamente
source-control-options-fetch-help = Verifica novos commits a cada 5 minutos e quando você volta ao HikariSub. Nunca pede login.

source-control-disk-and-staged = No disco ↔ em stage
source-control-staged-and-commit = Em stage ↔ último commit
source-control-disk-and-before-merge = No disco, com marcadores de conflito ↔ antes do merge
source-control-commit-and-parent = Commit { $name } ↔ commit pai
source-control-stashed-and-before = No stash ↔ commit anterior
source-control-previous-change = Alteração anterior
source-control-next-change = Próxima alteração
source-control-changes-mode = Mostrar alterações como
source-control-changes-layout = Layout
source-control-inline = Em linha
source-control-side-by-side = Lado a lado
source-control-unchanged-lines =
    { $count ->
        [0] 0 linhas inalteradas
        [one] { $count } linha inalterada
       *[other] { $count } linhas inalteradas
    }
source-control-unchanged-text-lines =
    { $count ->
        [0] 0 linhas inalteradas
        [one] { $count } linha inalterada
       *[other] { $count } linhas inalteradas
    }
source-control-column-start = Início
source-control-column-end = Fim
source-control-column-style = Estilo
source-control-column-actor = Ator
source-control-column-effect = Efeito
source-control-column-layer = Camada
source-control-column-margins = Margens
source-control-column-text = Texto
source-control-became-comment = Agora é comentário
source-control-became-dialogue = Não é mais comentário
source-control-no-differences = Os dois lados são iguais
source-control-no-file = sem arquivo
source-control-megabytes = { $size } MB
source-control-binary-file = Arquivo binário · { $old } → { $new }
source-control-file-too-large = Este arquivo é grande demais para comparar · { $old } → { $new }
source-control-stage-line = Preparar esta linha
source-control-stage-change = Preparar esta alteração
source-control-unstage-line = Remover esta linha do stage
source-control-unstage-change = Remover esta alteração do stage
source-control-discard-line = Descartar esta linha…
source-control-discard-change = Descartar esta alteração…
source-control-discard-line-title = Descartar alteração desta linha
source-control-discard-line-question = Reverter esta linha? Não é possível desfazer.
source-control-discard-change-title = Descartar esta alteração
source-control-discard-change-question = Reverter esta alteração? Não é possível desfazer.
source-control-changed-meanwhile = O arquivo mudou desde que esta visualização foi carregada, então nada foi aplicado. Recarregue e tente novamente.

source-control-compare-rows-with = Comparar linhas com…
source-control-last-commit = Último commit (HEAD)
source-control-recent-commits = Commits recentes
source-control-added-since = Adicionada desde { $name }
source-control-changed-since = Alterada desde { $name }: { $fields }
source-control-removed-since =
    { $count ->
        [0] 0 linhas removidas desde { $name }
        [one] { $count } linha removida desde { $name }
       *[other] { $count } linhas removidas desde { $name }
    }
source-control-field-comment = Comentário

source-control-line-history = Histórico da linha…
source-control-line-history-failed = Não foi possível ler o histórico da linha
source-control-not-committed-yet = Ainda sem commit
source-control-line-added = Adicionada
source-control-line-changed-text = { $fields } · "{ $old }" → "{ $new }"
source-control-line-converted-from = Convertida de { $name }
source-control-line-not-found-before = Nenhuma correspondência para esta linha em commits anteriores
source-control-line-more-before = Pode haver alterações mais antigas
source-control-line-shallow-clone = Este clone não tem commits mais antigos

source-control-set-up-drivers = Mesclar legendas com o HikariSub…
source-control-drivers-title = Mesclar legendas com o HikariSub
source-control-drivers-question =
    O Git vai mesclar e comparar arquivos .ass e .hss neste repositório linha a linha, inclusive no terminal. Isso atualiza .git/config neste clone com o caminho do HikariSub.

    O Git também vai parar de converter quebras de linha nesses arquivos e refazer o checkout dos arquivos inalterados cujas quebras de linha tinham sido convertidas.
source-control-drivers-lines =
    Adiciona estas linhas ao .gitattributes em um commit separado:

    { $lines }
source-control-drivers-now = Configurar
source-control-drivers-missing = Este repositório mescla legendas com o HikariSub. Configure isso para este clone.
source-control-define-drivers = Configurar
source-control-setting-up-drivers = Configurando…
source-control-drivers-failed = Não foi possível configurar a mesclagem com o HikariSub
source-control-drivers-unavailable = O Git não consegue iniciar o HikariSub a partir deste formato de pacote
source-control-drivers-done = Agora o Git mescla e compara legendas aqui com o HikariSub.
source-control-attributes-not-committed = .gitattributes já tinha alterações, então ainda não foi enviado em commit.
source-control-attributes-commit-failed = Não foi possível fazer commit de .gitattributes: { $reason }
source-control-attributes-kept =
    Estas linhas de .gitattributes já definem outro driver e continuam iguais:
    { $name }
source-control-line-ends-left =
    Estes arquivos mantêm suas quebras de linha por enquanto:
    { $name }
source-control-line-ends-failed = Nem todos os arquivos puderam passar por checkout novamente: { $reason }
source-control-left-has-changes = tem alterações
source-control-left-has-unsaved-edits = tem edições não salvas
source-control-left-failed = não pôde ser substituído

source-control-accounts-sites = Serviços Git
source-control-accounts-keywords = GitHub, GitLab, Codeberg, Forgejo, Gitea, entrar, token
source-control-accounts-about = Suas contas em serviços de hospedagem Git, usadas para clonar, fazer pull, push e pull requests. Os tokens ficam no gerenciador de senhas do sistema.
source-control-account-signed-out = Desconectado
source-control-account-signed-in = Conectado como { $name }
source-control-account-until-closed = Conectado como { $name } até o HikariSub fechar
source-control-account-sign-in = Entrar…
source-control-account-sign-out = Sair
source-control-sign-out-failed = Não foi possível sair
source-control-remove-host = Remover
source-control-connect-another = Conectar outro serviço…
source-control-account-sign-in-title = Entrar
source-control-type-this-code = Digite este código na página do serviço
source-control-copy-code = Copiar
source-control-open-page = Abrir { $name }
source-control-open-page-again = Abrir a página novamente
source-control-code-ends-in = O código expira em { $time }
source-control-sign-in-starting = Solicitando um código a { $name }…
source-control-sign-in-in-browser = Entre em { $name } no navegador e volte para cá.
source-control-sign-in-checking = Entrando em { $name }…
source-control-sign-in-denied = { $name } informou que o login foi cancelado.
source-control-sign-in-too-late = O login em { $name } expirou.
source-control-sign-in-not-offered = { $name } não suporta este método de login.
source-control-site-unreachable = Não foi possível alcançar { $name }. Verifique sua conexão.
source-control-site-asked-too-much = { $name } está limitando a taxa de requisições. O HikariSub vai aguardar antes de tentar novamente.
source-control-token-refused = { $name } recusou este login.
source-control-try-again = Tentar novamente
source-control-use-a-code = Usar um código
source-control-use-the-browser = Entrar pelo navegador
source-control-use-a-token = Usar um token
source-control-token = Token
source-control-token-help-github = Crie um token nas configurações de desenvolvedor. Tokens clássicos precisam de repo, workflow e read:org. Tokens granulares precisam de leitura e gravação em Contents, Pull requests e Actions, além de leitura em Commit statuses e Metadata.
source-control-token-help-gitlab = Crie um token de acesso pessoal nas preferências do seu perfil com o escopo api.
source-control-token-help-forgejo = Crie um token em Settings › Applications com write:repository, write:issue, read:user e read:organization. Para publicar novos repositórios, adicione write:user ou write:organization.
source-control-stay-until-closed = Permanecer conectado até o HikariSub fechar
source-control-connect-title = Conectar serviço Git
source-control-connect = Conectar
source-control-host-address = Endereço
source-control-look-up = Consultar
source-control-looking-up = Consultando…
source-control-host-is-known = { $name } já está na lista.
source-control-host-not-recognised = Não foi possível detectar o tipo de serviço. Escolha um tipo e informe o endereço da API.
source-control-host-kind = Tipo de serviço
source-control-host-api-url = Endereço da API
source-control-host-client-id = Client ID (opcional)
source-control-host-uses-app = Client ID: { $name }
source-control-client-id-help-github = Para login por código de dispositivo, crie um app OAuth nas configurações de desenvolvedor com a URL de retorno { $name } e o fluxo de dispositivo ativado (não precisa de client secret). Sem Client ID, entre com um token.
source-control-client-id-help-gitlab = Para login pelo navegador ou código de dispositivo, adicione um aplicativo nas preferências do perfil com o URI de redirecionamento { $name }, o escopo api e a opção Confidential desmarcada (não precisa de segredo). Sem Client ID, entre com um token.
source-control-client-id-help-forgejo = Para login pelo navegador, adicione um aplicativo OAuth2 em Settings › Applications com o URI de redirecionamento { $name } e a opção Confidential client desmarcada (não precisa de segredo). Sem Client ID, entre com um token.
source-control-edit-host = Editar…
source-control-edit-host-title = Editar serviço Git
source-control-edit-host-save = Salvar
source-control-signed-in-by-code = Código de dispositivo
source-control-signed-in-by-browser = Navegador
source-control-signed-in-by-token = Token
source-control-signed-in-with-rights = { $method } · { $scopes }
source-control-clone-from = De { $name }…
source-control-clone-pick = Clonar um dos seus repositórios
source-control-show-pull-requests-help = Mostra os pull requests do repositório do projeto
source-control-publish = Publicar em…
source-control-publish-title = Publicar repositório
source-control-publish-now = Publicar
source-control-publish-site = Serviço
source-control-publish-owner = Proprietário
source-control-publish-name = Nome
source-control-publish-about = Descrição (opcional)
source-control-publish-private = Privado
source-control-publish-private-help = Somente você e as pessoas que você convidar podem vê-lo.
source-control-publish-private-shared-help = Visível para membros da organização ou grupo e pessoas que você convidar.
source-control-publish-public-help = Qualquer pessoa pode vê-lo.
source-control-publish-sign-in-first = Entre no serviço de hospedagem Git onde você deseja publicar.
source-control-publish-by-hand = Crie um repositório vazio na página do { $name } no navegador e cole a URL aqui.
source-control-publish-address = Endereço
source-control-publishing = Publicando…
source-control-publish-failed = Não foi possível publicar o repositório
source-control-published = Este repositório foi publicado. O push envia novos commits para lá.
source-control-sign-in-at = Entrar em { $name }
source-control-pr-no-remote = Publique este repositório em um serviço Git para trabalhar com pull requests.
source-control-pr-not-at-site = O remoto deste repositório não está em um serviço Git, então ele não tem pull requests.
source-control-pr-unknown-site = O HikariSub ainda não reconhece { $name }.
source-control-pr-signed-out = Entre para ver os pull requests aqui.
source-control-pr-show-more = Mostrar mais
source-control-pr-open-at-site = Abrir no navegador
source-control-pr-copy-link = Copiar link
source-control-pr-verified = Verificado
source-control-pr-detail = { $author } · { $branch } → { $base } · { $age }
source-control-pr-approved = Aprovado
source-control-pr-changes-requested = Alterações solicitadas
source-control-pr-approvals = { $given } de { $needed } aprovações
source-control-pr-status = #{ $number } { $title }. { $state }
source-control-pr-asks-for-review = Revisão solicitada
source-control-checks-passed = Verificações aprovadas
source-control-checks-failed = Verificações falharam
source-control-checks-running = Verificações em andamento
source-control-pr-create-title = Criar pull request
source-control-mr-create-title = Criar merge request
source-control-pr-create-now = Criar
source-control-pr-title = Título
source-control-pr-description = Descrição
source-control-pr-base = Base
source-control-pr-as-draft = Rascunho
source-control-pr-creating = Criando pull request…
source-control-pr-pushes-and-asks = Faz push de { $branch } para { $from } e abre uma solicitação de merge em { $to }.
source-control-pr-asks = Abre uma solicitação para mesclar { $branch } de { $from } em { $to }.
source-control-pr-not-created = Não foi possível criar o pull request
source-control-pr-created = Pull request #{ $number } criado.
source-control-mr-created = Merge request !{ $number } criado.
source-control-options-notifications = Notificações na área de trabalho
source-control-options-notifications-help = Avisa quando alguém pede sua revisão ou quando as verificações terminam na sua branch.
source-control-options-grid = Grade
source-control-options-row-marks = Marcar linhas alteradas
source-control-options-row-marks-help = Marca as linhas alteradas desde o último commit
source-control-options-line-history = Mostrar quem alterou uma linha por último
source-control-options-line-history-help = Passe o mouse sobre o número da linha para ver o commit
source-control-pr-open = Abrir pull request
source-control-mr-open = Abrir merge request
source-control-pr-conversation = Conversa
source-control-pr-files = Arquivos ({ $count })
source-control-pr-files-label = Arquivos alterados
source-control-pr-checks = Verificações ({ $count })
source-control-pr-checks-label = Verificações
source-control-pr-wants = { $author } quer mesclar { $branch } em { $base }
source-control-pr-check-out = Fazer checkout
source-control-pr-checked-out = Checkout feito
source-control-pr-merge = Fazer merge
source-control-pr-merge-methods = Outras formas de merge
source-control-pr-merge-commit = Commit de merge
source-control-pr-squash = Squash e merge
source-control-pr-rebase = Rebase e merge
source-control-pr-merge-question = Mesclar #{ $number } em { $base }?
source-control-pr-mark-ready = Marcar como pronto para revisão
source-control-pr-to-draft = Converter em rascunho
source-control-pr-close = Fechar…
source-control-pr-close-title = Fechar pull request
source-control-pr-close-question = Fechar #{ $number } sem fazer merge?
source-control-pr-close-now = Fechar
source-control-more = Mais
source-control-pr-blocked-account = Sua conta não pode fazer merge aqui
source-control-pr-blocked-draft = Rascunhos não podem ser mesclados
source-control-pr-blocked-conflicts = Há conflitos
source-control-pr-blocked-behind = A branch está atrás da branch base
source-control-pr-blocked-approvals = { $count ->
    [0] 0 aprovações necessárias
    [one] 1 aprovação necessária
   *[other] { $count } aprovações necessárias
}
source-control-pr-blocked-approval = Aprovação necessária
source-control-pr-blocked-threads = Resolva as discussões abertas primeiro
source-control-pr-blocked-unknown = Verificando se pode ser mesclado…
source-control-pr-blocked-rule = Bloqueado por uma regra do repositório
source-control-pr-no-description = Sem descrição
source-control-pr-did-approve = { $author } aprovou
source-control-pr-did-request-changes = { $author } solicitou alterações
source-control-pr-did-review = { $author } revisou
source-control-pr-was-dismissed = A revisão de { $author } foi dispensada
source-control-pr-write-comment = Escreva um comentário
source-control-pr-write-reply = Escreva uma resposta
source-control-pr-comment = Comentar
source-control-pr-comment-here = Comentar nesta linha
source-control-pr-approve = Aprovar
source-control-pr-request-changes = Solicitar alterações
source-control-pr-review-summary = Resumo da sua revisão
source-control-pr-pending = { $count ->
    [0] Revisão pendente · 0 comentários
    [one] Revisão pendente · 1 comentário
   *[other] Revisão pendente · { $count } comentários
}
source-control-pr-submit = Enviar revisão
source-control-pr-submit-as = Enviar como…
source-control-pr-maybe-sent = { $name } excedeu o tempo limite. Seu envio pode ter sido concluído; verifique antes de enviar novamente.
source-control-pr-new-commits = Há novos commits.
source-control-pr-default-branch = Branch padrão
source-control-pr-new-commits-wait = Há novos commits disponíveis. Envie ou descarte seus comentários pendentes para carregá-los.
source-control-pr-show-new-commits = Mostrá-los
source-control-pr-read-the-rest = Ler o restante no navegador
source-control-pr-leave-title = Comentários não enviados
source-control-pr-leave-question = Seus comentários pendentes ainda não foram enviados e serão perdidos.
source-control-pr-leave-now = Descartar e fechar
source-control-pr-resolved = Resolvido
source-control-pr-outdated = Desatualizado
source-control-pr-comment-count = { $count ->
    [0] 0 comentários
    [one] 1 comentário
   *[other] { $count } comentários
}
source-control-pr-thread-count = { $count ->
    [0] 0 discussões
    [one] 1 discussão
   *[other] { $count } discussões
}
source-control-pr-reply = Responder
source-control-pr-resolve = Resolver
source-control-pr-unresolve = Reabrir
source-control-pr-new-comment = Novo comentário
source-control-pr-pending-comment = Comentário pendente
source-control-pr-draft-by-ai = Rascunho · IA
source-control-pr-review-with-ai = Revisar com IA
source-control-pr-ai-reviewing = Redigindo uma revisão. Nada é publicado até você enviar.
source-control-pr-stop-ai-review = Parar
source-control-pr-ai-review-failed = Não foi possível escrever uma revisão
source-control-pr-ai-review-ready = Revisão escrita
source-control-pr-ai-no-review = O modelo não retornou uma revisão válida. Tente novamente.
source-control-pr-ai-read-a-part = Este pull request é grande, então apenas parte do diff foi revisada.
source-control-pr-add-to-review = Adicionar à revisão
source-control-pr-edit-comment = Editar
source-control-pr-remove-comment = Remover
source-control-pr-suggested-change = Alteração sugerida
source-control-pr-took-seconds = { $seconds } s
source-control-pr-took-minutes = { $minutes } min { $seconds } s
source-control-pr-no-checks = Nenhuma verificação foi executada para este pull request.
source-control-pr-run-failed-again = Reexecutar com falha
source-control-pr-skipped = Ignorada
source-control-pr-open-log = Abrir registro
source-control-pr-fetching = Buscando o pull request…
source-control-pr-not-fetched = Não foi possível ler os arquivos alterados
source-control-pr-reading-files = Lendo os arquivos alterados…
source-control-pr-trust-to-fetch = Confie nesta pasta para buscar os arquivos alterados.
source-control-pr-try-again = Tentar novamente
source-control-pr-apply-suggestion = Aplicar sugestão
source-control-pr-open-to-apply = Abra o arquivo para aplicá-la
source-control-pr-suggestion-applied = Sugestão aplicada em { $name }. Ainda não foi salva.
source-control-pr-suggestion-does-not-fit = Não é possível aplicar esta sugestão: a linha mudou ou a sugestão adiciona ou remove linhas.
source-control-open-review-thread = Abrir a discussão de revisão
source-control-clone-url-invalid = Informe um endereço de repositório https://, ssh:// ou git@
source-control-clone-your-github-repos = Seus repositórios no GitHub
source-control-clone-filter-repos = Filtrar repositórios…
source-control-clone-include-private = Incluir repositórios privados…
source-control-clone-connecting-github = Conectando…
source-control-clone-cancel-connect = Cancelar
source-control-clone-loading-repos = Carregando repositórios…
source-control-clone-no-repos = Nenhum repositório encontrado.
source-control-clone-no-matching-repos = Nenhum repositório correspondente.
source-control-clone-private-badge = Privado
source-control-clone-refresh-repos = Atualizar
source-control-clone-retry = Tentar novamente
source-control-github-clone-section = Clonagem do GitHub
source-control-github-clone-description = Conecte o HikariSub Repository Reader GitHub App somente leitura (Contents: read, Metadata: read) para navegar e clonar repositórios privados do GitHub. Commits, pulls e pushes continuam em Controle de versão.
source-control-github-clone-connected = Repositórios privados do GitHub conectados.
source-control-github-clone-not-connected = Apenas repositórios públicos do GitHub são listados até você conectar repositórios privados.
source-control-github-clone-connect = Conectar repositórios privados…
source-control-github-clone-disconnect = Desconectar
source-control-github-clone-open-browser = Abrir navegador novamente
