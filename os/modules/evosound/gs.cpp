#include "gs.hpp"
#include <initializer_list>
#include "env.hpp"

namespace evo {
namespace {
enum : uint8_t { Forget = 0x00, Pages = 0x23, Volume = 0x2A, LoadModule = 0x30, Play = 0x31, Stop = 0x32, Continue = 0x33, Jump = 0x65, Tempo = 0x66,
                 OpenStream = 0xD1, CloseStream = 0xD2, Reset = 0xF3 };
constexpr uint32_t long_time = 5000;  // мс: перед игрой карта готовит звуки модуля, до полутора секунд
}  // namespace

// Послать команду и дождаться, пока карта её возьмёт.
uint8_t GeneralSound::command(uint8_t code) {
  uint8_t result = script_.out(port_gs_command, code).wait(port_gs_command, gs_command_busy, 0).run(orders_);
  // Один шаг ждёт четверть секунды; занятую карту ждать дальше, но команду не повторять: она уже в порту.
  for (const uint32_t start = env::millis(); result == EVO_E_WAIT && env::millis() - start < long_time; )
    result = script_.wait(port_gs_command, gs_command_busy, 0).run(orders_);
  return result;
}

// Команда с числом: оно ложится в порт данных раньше команды. Прежнее значение карта отвечает туда же: забрать, чтобы не мешало.
uint8_t GeneralSound::set(uint8_t code, uint8_t value) {
  uint8_t old = 0, result = script_.out(port_gs_data, value).run(orders_);
  if (result == EVO_OK) result = command(code);
  return result == EVO_OK ? answer(old) : result;
}

uint8_t GeneralSound::begin() {
  // Забыть недочитанные байты и ответы, начать программу карты сначала; первый ответ (о страницах памяти) — проснулась.
  uint8_t result = command(Forget);
  if (result == EVO_OK) result = command(Reset);
  if (result == EVO_OK) result = command(Pages);
  if (result == EVO_OK) { script_.wait(port_gs_command, gs_data_busy, gs_data_busy); result = answer(pages_); }
  if (result == EVO_OK) result = command(LoadModule);
  return result == EVO_OK ? command(OpenStream) : result;
}

uint8_t GeneralSound::feed(const uint8_t* data, size_t size) {
  while (size) {
    const size_t part = size < script_.block_room() ? size : script_.block_room();
    const uint8_t result = script_.block(port_gs_data, port_gs_command, gs_data_busy, 0, data, part).run(orders_);
    if (result != EVO_OK) return result;
    data += part;
    size -= part;
  }
  return EVO_OK;
}

uint8_t GeneralSound::finish() {
  // Последний байт карта ещё могла не взять: закрыть поток раньше — потерять его.
  uint8_t result = script_.wait(port_gs_command, gs_data_busy, 0).run(orders_);
  if (result == EVO_OK) result = command(CloseStream);
  // Номер загруженного модуля карта кладёт в порт данных; с ним же ей велят играть.
  return result == EVO_OK ? answer(module_) : result;
}

uint8_t GeneralSound::start() { return set(Play, module_); }
uint8_t GeneralSound::volume(uint8_t level) { return set(Volume, level); }

// Скорость и темп у карты остались от места, где она играла. Команда для них одна: до 31 — скорость, дальше — темп; ответа на неё нет.
uint8_t GeneralSound::jump(uint8_t position, uint8_t speed, uint8_t tempo) {
  uint8_t result = set(Jump, position);
  for (const uint8_t value : {speed, tempo}) {
    if (result == EVO_OK) result = script_.out(port_gs_data, value).run(orders_);
    if (result == EVO_OK) result = command(Tempo);
  }
  return result;
}

uint8_t GeneralSound::pause() { return command(Stop); }
uint8_t GeneralSound::resume() { return command(Continue); }
uint8_t GeneralSound::stop() { return command(Reset); }

}  // namespace evo
