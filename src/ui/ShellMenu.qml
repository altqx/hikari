import QtQuick
import QtQuick.Controls
import Hikari.Ui

Menu {
    id: menu
    property string iconRole
    property string help
    property string shortcutText
    property string detailText
    // False hides this submenu's row in its parent menu.
    property bool shown: true
    // Rows draw their labels from the first opening on, so unopened menus cost little at start (#1334).
    property bool hasOpened: false
    property Component lazyContent
    property MenuContent lazyItems
    signal built()
    // Qt Quick buttons outside a hidden parent take their Alt+mnemonic keys from the window.
    function prepare(holder) {
        if (!lazyContent || lazyItems)
            return
        lazyItems = lazyContent.createObject(menu)
        for (const item of lazyItems.items)
            if (item instanceof Item)
                item.parent = holder
    }
    function build() {
        if (!lazyContent || lazyItems?.placed)
            return
        if (!lazyItems)
            lazyItems = lazyContent.createObject(menu)
        for (const item of lazyItems.items) {
            if (item instanceof Menu)
                addMenu(item)
            else if (item instanceof Item)
                addItem(item)
        }
        lazyItems.placed = true
        layOut()
        built()
    }
    function layOut() {
        const list = contentItem as ListView
        list?.forceLayout()
    }
    // Qt misplaces an in-window popup inside a KDDockWidgets floating window (#1186).
    property bool ownWindowWhenFloating: false
    popupType: ownWindowWhenFloating && parent?.Window.window?.transientParent ? Popup.Window : Popup.Item
    function keepOnScreen() {
        if (!parent || !background || (parent as MenuItem)?.subMenu === menu)
            return
        const by = ShellMenus.shiftOnScreen(background, parent)
        if (by.x !== 0)
            x += by.x
        if (by.y !== 0)
            y += by.y
    }
    onOpened: {
        layOut()
        keepOnScreen()
    }
    onAboutToShow: {
        ShellMenus.menuShowing()
        hasOpened = true
        build()
        StatusHelp.menuOpened()
    }
    onAboutToHide: StatusHelp.menuClosed()
    Component.onDestruction: if (visible) StatusHelp.menuClosed()
    icon.source: iconRole.length === 0 ? ""
        : IconTheme.image(iconRole, enabled ? IconTheme.normal : IconTheme.disabled,
                          enabled ? IconTheme.accent : IconTheme.disabled, mirrored && IconTheme.mirrors(iconRole))
    icon.color: "transparent"
    icon.width: 16
    icon.height: 16
    delegate: ShellMenuItem {}
    // AT-SPI and UI Automation list a menu's items in stacking order; the list view stacks an item it adopts later last.
    function restack() {
        for (let i = count - 2; i >= 0; --i)
            ShellMenus.stackBefore(itemAt(i), itemAt(i + 1))
    }
    Connections {
        target: (menu.contentItem as Flickable)?.contentItem ?? null
        function onChildrenChanged() { menu.restack() }
    }
}
