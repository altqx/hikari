#pragma once

#include <vector>

namespace hikari::application {

// The order Settings › Shortcuts lists a context's commands in, as docs/ux/shortcut-order.md states it.
// For Global this holds only the commands off the menu bar; the menu bar's own order comes first at run time.
const std::vector<int> &hotkeyOrder(int type);

}
