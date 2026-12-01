#include "hikari/application/hotkey_order.h"

#include "hikari/application/hotkeys.h"
#include "hikari/application/visual_tools.h"

namespace hikari::application {

namespace {

std::vector<int> globalOffTheMenu()
{
    return {
        5301, 5155, 5154, 5221, 5222, 5223,
        5150, 5151, 5166, 5156, 5157, 5357, 5152, 5153, 5359, 5360, 5266, 5267, 5282,
        5271, 5272, 5273, 5274, 5275,
        5276, 5277, 5278, 5279, 5280, 5281,
        5307, 5306, 5309, 5308, 5311, 5310, 5313, 5312, 5315, 5314, 5317, 5316,
        5285, 5286, 5287, 5288, 5289, 5290, 5291, 5292, 5293,
        5294, 5295, 5296, 5297, 5298, 5299, 5334, 5335,
        5303, 5336, 5168, 5373,
        5158, 5159, 5304, 5305, 5300, 5215,
        5167,
        5029,
        5283, 5284, 5252, 5253, 5251, 5248, 5247, 5245, 5246, 5249, 5250,
        5254, 5243, 5242, 5345,
    };
}

std::vector<int> grid()
{
    return {
        4514, 4515, 4516, 4517, 4518, 4519,
        4527, 4526, 4559, 4560,
        4528, 4529, 4530, 4547,
        4521, 4522, 4523, 4524, 4525, 4557, 4558,
        4551, 4552, 4555, 4556,
        4554, 4553, 4548, 4549, 4550,
        4520,
        4542, 4536, 4535, 4538, 4537, 4539, 4540, 4541, 4544, 4543, 4545, 4546,
        4534,
        4001, 4002, 4004, 4008, 4016, 4032, 4064, 4128, 4256, 4512, 4513,
    };
}

std::vector<int> editor()
{
    std::vector<int> out{
        3010, 3011, 3019, 3017, 3018,
        3123, 3124, 3125,
        3120, 3121, 3122,
        3012, 3013, 3001, 3002, 3000, 3006, 3007, 3008, 3009, 3014,
        3015, 3016, 3003, 3004, 3126, 3005,
        3020, 3021, 3022, 3023, 3024, 3025, 3026, 3027, 3028, 3029,
    };
    for (int id = kEditorTagButton1; id <= kEditorTagButton20; ++id)
        out.push_back(id);
    return out;
}

std::vector<int> video()
{
    std::vector<int> out{
        2000, 2001, 2003, 2002, 2004, 2005, 2010, 2011, 2008, 2009, 2007, 2006, 2013,
        2012, 2021, 2015, 2014,
        2017, 2018, 2019, 2020, 2042, 2041,
    };
    for (const visual::Family family : visual::railOrder())
        out.push_back(hotkeyIdOf(visual::familyInfo(family).hotkey));
    out.insert(out.end(), {2034, 2035, 2036, 2037, 2038, 2039, 2045, 2040});
    return out;
}

std::vector<int> audio()
{
    return {
        1011, 1001, 1012, 1002, 1015, 1016, 1017, 1018, 1019, 1020, 1021, 1022, 1031, 1032,
        1013, 1003, 1014, 1004, 1024, 1023, 1025, 1033, 1034,
        1010, 1000, 1035, 1026, 1027,
        1028, 1029, 1030,
    };
}

std::vector<int> nodeGraph()
{
    std::vector<int> out;
    for (const auto &[id, name] : hotkeyNames())
        if (hotkeyType(id) == NodeGraphHotkey)
            out.push_back(id);
    return out;
}

}

const std::vector<int> &hotkeyOrder(int type)
{
    static const std::vector<int> orders[kHotkeyWindows] = {globalOffTheMenu(), grid(),  editor(),
                                                             video(),           audio(), nodeGraph()};
    static const std::vector<int> none;
    return type >= 0 && type < kHotkeyWindows ? orders[type] : none;
}

}
