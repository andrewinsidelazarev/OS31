#include "gs.hpp"
#include "env.hpp"

namespace evo {
namespace {
enum : uint8_t { Forget = 0x00, Pages = 0x23, LoadModule = 0x30, Play = 0x31, Stop = 0x32, Continue = 0x33, Position = 0x60, Row = 0x61,
                 OpenStream = 0xD1, CloseStream = 0xD2, Reset = 0xF3 };
constexpr uint32_t reset_time = 3000;  // мс: сброс программы карты — до двух секунд
}  // namespace

// Послать команду и дождаться, пока карта её возьмёт.
uint8_t GeneralSound::command(uint8_t code) {
  uint8_t result = script_.out(port_gs_command, code).wait(port_gs_command, gs_command_busy, 0).run(orders_);
  // Один шаг ждёт четверть секунды; занятую карту ждать дальше, но команду не повторять: она уже в порту.
  for (const uint32_t start = env::millis(); result == EVO_E_WAIT && env::millis() - start < reset_time; )
    result = script_.wait(port_gs_command, gs_command_busy, 0).run(orders_);
  return result;
}

uint8_t GeneralSound::begin() {
  // Забыть недочитанные байты и ответы, начать программу карты сначала; первый ответ (о страницах памяти) — проснулась.
  uint8_t result = command(Forget), pages = 0;
  if (result == EVO_OK) result = command(Reset);
  if (result == EVO_OK) result = command(Pages);
  if (result == EVO_OK) { script_.wait(port_gs_command, gs_data_busy, gs_data_busy); result = answer(pages); }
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
  uint8_t result = script_.wait(port_gs_command, gs_data_busy, 0).run(orders_), module = 0;
  if (result == EVO_OK) result = command(CloseStream);
  // Номер загруженного модуля карта кладёт в порт данных; его же возвращают ей и велят играть.
  if (result == EVO_OK) result = answer(module);
  if (result == EVO_OK) result = script_.out(port_gs_data, module).run(orders_);
  return result == EVO_OK ? command(Play) : result;
}

uint8_t GeneralSound::pause() { return command(Stop); }
uint8_t GeneralSound::resume() { return command(Continue); }
uint8_t GeneralSound::stop() { return command(Reset); }

uint8_t GeneralSound::where(uint8_t& position, uint8_t& row) {
  uint8_t result = command(Position);
  if (result == EVO_OK) result = answer(position);
  if (result == EVO_OK) result = command(Row);
  return result == EVO_OK ? answer(row) : result;
}

}  // namespace evo
