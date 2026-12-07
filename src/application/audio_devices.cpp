#include "hikari/application/audio_devices.h"

#include <algorithm>
#include <utility>

namespace hikari::application {

OutputRoute resolveOutputRoute(const std::vector<SystemOutputDevice> &devices, std::string_view chosenId)
{
    if (!chosenId.empty())
        if (const auto it = std::ranges::find(devices, chosenId, &SystemOutputDevice::id); it != devices.end())
            return {it->id, it->name, false};
    if (const auto it = std::ranges::find(devices, true, &SystemOutputDevice::isDefault); it != devices.end())
        return {it->id, it->name, true};
    if (!devices.empty())
        return {devices.front().id, devices.front().name, true};
    return {};
}

FirstListingInBackground::FirstListingInBackground(std::unique_ptr<AudioDevicesPort> inner, List firstList,
                                                   Run background, Run post)
    : m_state(std::make_shared<State>(State{std::move(inner)})), m_gate(std::make_shared<Gate>()),
      m_firstList(std::move(firstList)), m_background(std::move(background)), m_post(std::move(post))
{
}

FirstListingInBackground::~FirstListingInBackground()
{
    if (!m_gate)
        return;
    const std::lock_guard lock(m_gate->mutex);
    m_gate->open = false;
}

std::vector<SystemOutputDevice> FirstListingInBackground::outputs() const
{
    if (m_state->listed)
        return m_state->inner->outputs();
    if (!std::exchange(m_started, true))
        m_background([list = m_firstList, gate = m_gate, post = m_post, state = std::weak_ptr<State>(m_state)] {
            list();
            const std::lock_guard lock(gate->mutex);
            if (!gate->open)
                return;
            post([state] {
                const auto s = state.lock();
                if (!s)
                    return;
                s->listed = true;
                s->inner->setChangedCallback([weak = std::weak_ptr<State>(s)] {
                    if (const auto t = weak.lock(); t && t->changed)
                        t->changed();
                });
                if (s->changed)
                    s->changed();
            });
        });
    return {};
}

void FirstListingInBackground::setChangedCallback(std::function<void()> changed)
{
    m_state->changed = std::move(changed);
}

AudioOutputRouting::AudioOutputRouting(AudioDevicesPort &devices, std::function<std::string()> chosen, Moved moved,
                                       std::function<void()> listChanged)
    : m_devices(devices), m_chosen(std::move(chosen)), m_moved(std::move(moved)), m_listChanged(std::move(listChanged))
{
    m_route = resolveOutputRoute(m_devices.outputs(), m_chosen());
    m_devices.setChangedCallback([this] {
        refresh();
        if (m_listChanged)
            m_listChanged();
    });
}

AudioOutputRouting::~AudioOutputRouting()
{
    m_devices.setChangedCallback({});
}

void AudioOutputRouting::refresh()
{
    OutputRoute route = resolveOutputRoute(m_devices.outputs(), m_chosen());
    if (route == m_route)
        return;
    m_route = std::move(route);
    if (m_moved)
        m_moved(m_route);
}

std::vector<OutputDeviceChoice> outputDeviceChoices(const std::vector<SystemOutputDevice> &devices,
                                                    std::string_view chosenId, std::string_view chosenName)
{
    using Kind = OutputDeviceChoice::Kind;
    std::vector<OutputDeviceChoice> out{{Kind::SystemDefault, {}, {}}};
    for (const auto &device : devices)
        out.push_back({Kind::Device, device.id, device.name});
    if (!chosenId.empty() && std::ranges::find(devices, chosenId, &SystemOutputDevice::id) == devices.end())
        out.push_back({Kind::Missing, std::string(chosenId), std::string(chosenName.empty() ? chosenId : chosenName)});
    return out;
}

}
