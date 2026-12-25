// Сторож на границе с контроллером Bluetooth: какие соединения есть и сколько места в контроллере осталось.
//
// Всё это он узнаёт сам, читая проходящие мимо события, и сообщение, на котором контроллер споткнулся бы, не пропускает.
// Железа здесь нет, поэтому на ПК его проверяет tests/bluetooth/test_guard.py.
//
// Где что лежит в сообщениях — Bluetooth Core Specification, том 4, часть E. Числа там от младшего байта к старшему.
#pragma once
#include <cstdint>
#include "hci.h"

class Guard {
 public:
  // Мимо прошло сообщение контроллера.
  void seen(const uint8_t* m, uint32_t length) {
    if (length < 3 || m[0] != HCI_EVENT || length < 3u + m[2]) return;
    const uint8_t* const p = m + 3;          // тело события
    const uint32_t size = m[2];
    switch (m[1]) {
      case 0x0E:                             // Command Complete: сколько приказов можно ещё, на какой ответ, сам ответ
        if (size < 3) return;
        commands_ = p[0] != 0;
        if (size >= 11 && word(p + 1) == 0x1005 && !p[3]) classic_ = {word(p + 4), word(p + 7), 0};           // Read Buffer Size
        if (size >= 7 && (word(p + 1) == 0x2002 || word(p + 1) == 0x2060) && !p[3]) le_ = {word(p + 4), p[6], 0};  // LE Read Buffer Size
        return;
      case 0x0F:                             // Command Status
        if (size >= 4) commands_ = p[1] != 0;
        return;
      case 0x03:                             // Connection Complete: состояние, номер, адрес, вид. Звук (вид 0 и 2) — не ACL
        if (size >= 11 && !p[0] && p[9] == 1) add(word(p + 1), false);
        return;
      case 0x05:                             // Disconnection Complete: всё недосланное контроллер выбросил
        if (size >= 3 && !p[0]) remove(word(p + 1));
        return;
      case 0x13:                             // Number Of Completed Packets: число записей, в каждой — соединение и сколько ушло
        if (!size) return;
        for (uint32_t i = 0; i < p[0] && 5 + 4 * i <= size; ++i) release(word(p + 1 + 4 * i), word(p + 3 + 4 * i));
        return;
      case 0x3E:                             // события LE: три вида «соединились», начало у всех одно
        if (size >= 4 && (p[0] == 0x01 || p[0] == 0x0A || p[0] == 0x29) && !p[1]) add(word(p + 2), true);
        return;
    }
  }

  // Можно ли послать это контроллеру. OS_OK — можно, и место под него уже занято. OS_E_NOT_FOUND — такого соединения нет:
  // чаще всего оно только что кончилось, а служба ещё не знает. Такой пакет просто выбросить.
  int allow(const uint8_t* m, uint32_t length) {
    if (length > HCI_MESSAGE) return OS_E_BAD_VALUE;
    if (m[0] == HCI_COMMAND) {
      if (length < 4 || length != 4u + m[3]) return OS_E_BAD_VALUE;
      if (forbidden(word(m + 1))) return OS_E_DENIED;
      if (!commands_) return OS_E_BUSY;
      commands_ = false;
      return OS_OK;
    }
    if (m[0] != HCI_DATA) return OS_E_DENIED;
    if (length < 5 || length != 5u + word(m + 3)) return OS_E_BAD_VALUE;
    if (m[2] >> 6) return OS_E_DENIED;       // рассылка всем сразу: здесь она никому не нужна
    Connection* const c = find(word(m + 1) & 0xFFF);
    if (!c) return OS_E_NOT_FOUND;
    Room& room = c->le ? le_ : classic_;
    if (length - 5 > room.size) return OS_E_BAD_VALUE;
    if (room.inside >= room.count) return OS_E_BUSY;
    ++room.inside;
    ++c->inside;
    return OS_OK;
  }

  // Объявление чужого устройства — то, что не жалко потерять.
  static bool advertisement(const uint8_t* m, uint32_t length) {
    return length >= 4 && m[0] == HCI_EVENT && ((m[1] == 0x3E && (m[3] == 0x02 || m[3] == 0x0D)) || m[1] == 0x02 || m[1] == 0x22 || m[1] == 0x2F);
  }

 private:
  struct Room { uint16_t size, count, inside; };           // сколько байтов в пакете, сколько пакетов помещается, сколько уже там
  struct Connection { bool used, le; uint16_t handle, inside; };

  static uint16_t word(const uint8_t* p) { return p[0] | p[1] << 8; }
  static bool forbidden(uint16_t command) {
    const uint16_t group = command >> 10;
    if (!command || group == 0x3F || group == 0x06) return true;      // приказы производителя и испытаний
    switch (command) {
      case 0x0C03:                                         // Reset: вместо него HCI_WATCH
      case 0x0C31: case 0x0C33: case 0x0C35:               // счёт места у хозяина: контроллер стал бы ждать нас, а на последний и не отвечает
      case 0x201D: case 0x201E: case 0x201F: case 0x2033: case 0x2034: case 0x204F: case 0x2050: case 0x207B: case 0x207C:  // испытания передатчика LE
        return true;
    }
    return false;
  }
  Connection* find(uint16_t handle) {
    for (Connection& c : connections_) if (c.used && c.handle == handle) return &c;
    return nullptr;
  }
  void add(uint16_t handle, bool le) {
    handle &= 0xFFF;
    remove(handle);
    for (Connection& c : connections_) if (!c.used) { c = {true, le, handle, 0}; return; }
  }
  void remove(uint16_t handle) {
    if (Connection* const c = find(handle & 0xFFF)) { release(handle, c->inside); c->used = false; }
  }
  void release(uint16_t handle, uint16_t count) {
    Connection* const c = find(handle & 0xFFF);
    if (!c) return;
    if (count > c->inside) count = c->inside;
    c->inside -= count;
    (c->le ? le_ : classic_).inside -= count;
  }

  Connection connections_[20] = {};
  Room classic_ = {}, le_ = {};
  bool commands_ = true;                                   // только что включённый контроллер готов к одному приказу
};
