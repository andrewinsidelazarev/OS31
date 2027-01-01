#include "module.hpp"
#include <cstdlib>
#include <cstring>
#include "elf.hpp"
#include "esp_app_desc.h"
#include "esp_attr.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "esp_partition.h"
#include "esp_ota_ops.h"
#include "esp_rom_crc.h"
#include "esp_timer.h"
#include "process.hpp"
#include "release.h"

namespace os {

static const char* const tag = "modules";
static Module* modules;            // таблица модулей из пакета
static Port* interfaces[interface_limit];  // порты интерфейсов: по одному на имя
static int interface_count;
static TaskHandle_t manager;

// ---- Описание ----

static bool parse_version(const char* text, uint16_t& major, uint16_t& minor) {
  char* end;
  major = strtoul(text, &end, 10);
  if (end == text || *end != '.') return false;
  const char* const second = end + 1;
  minor = strtoul(second, &end, 10);
  return end != second && !*end;
}

static uint32_t parse_size(const char* text) {
  char* end;
  uint32_t value = strtoul(text, &end, 10);
  if (*end == 'K') { value *= 1024; ++end; }
  else if (*end == 'M') { value *= 1024 * 1024; ++end; }
  return *end ? 0 : value;
}

static bool good_name(const char* name) {
  for (; *name; ++name) if (!(*name >= 'a' && *name <= 'z') && !(*name >= 'A' && *name <= 'Z') && !(*name >= '0' && *name <= '9') && *name != '-' && *name != '_') return false;
  return true;
}

// Строка — слово и значения через пробел; пустые и начатые с # пропускаются. Неизвестное слово — ошибка: лучше
// отказать сразу, чем молча не выполнить то, о чём модуль просил.
int Description::parse(const char* source, uint32_t size, const char** error) {
  text = static_cast<char*>(heap_caps_malloc(size + 1, MALLOC_CAP_SPIRAM));
  if (!text) { *error = "out of memory"; return OS_E_NO_MEMORY; }
  memcpy(text, source, size);
  text[size] = 0;
  *error = "bad module description";
  const char* line = text;
  while (*line) {
    const char* end = strchr(line, '\n');
    if (!end) end = line + strlen(line);
    char row[128];
    const uint32_t length = end - line;
    if (length >= sizeof row) return OS_E_BAD_MODULE;
    memcpy(row, line, length);
    row[length] = 0;
    line = *end ? end + 1 : end;
    char* rest = row;
    const char* const key = strsep(&rest, " \t\r");
    if (!*key || *key == '#') continue;
    const char* const value = rest ? strsep(&rest, " \t\r") : "";
    const char* const extra = rest ? strsep(&rest, " \t\r") : "";
    if (!*value) return OS_E_BAD_MODULE;
    if (!strcmp(key, "abi")) {  // сборка пишет её первой: в описании для новой ОС дальше могут идти слова, которых эта не знает
      if (strtoul(value, nullptr, 10) > OS_ABI_VERSION) { *error = "made for a newer OS"; return OS_E_NEWER; }
    } else if (!strcmp(key, "name")) {
      // Имя видит пользователь, и по нему его узнают службы: ничего, кроме простых букв и цифр.
      if (strlcpy(name, value, sizeof name) >= sizeof name || !good_name(name)) return OS_E_BAD_MODULE;
    } else if (!strcmp(key, "kind")) {
      kind = !strcmp(value, "driver") ? OS_KIND_DRIVER : !strcmp(value, "service") ? OS_KIND_SERVICE : !strcmp(value, "program") ? OS_KIND_PROGRAM : 0;
      if (!kind) return OS_E_BAD_MODULE;
    } else if (!strcmp(key, "version")) {
      uint32_t part[3] = {};
      if (sscanf(value, "%lu.%lu.%lu", &part[0], &part[1], &part[2]) != 3) return OS_E_BAD_MODULE;
      version = part[0] << 16 | part[1] << 8 | part[2];
    } else if (!strcmp(key, "needs") || !strcmp(key, "wants") || !strcmp(key, "provides")) {
      const bool mine = key[0] == 'p';
      int& count = mine ? provide_count : need_count;
      if (count == (mine ? provide_limit : need_limit)) return OS_E_BAD_MODULE;
      Need& need = (mine ? provides : needs)[count++];
      if (strlcpy(need.name, value, sizeof need.name) >= sizeof need.name || !parse_version(extra, need.major, need.minor)) return OS_E_BAD_MODULE;
      need.optional = key[0] == 'w';
      const char* const whom = rest && mine ? strsep(&rest, " \t\r") : "";
      need.for_programs = !strcmp(whom, "programs");
      if (*whom && !need.for_programs) return OS_E_BAD_MODULE;
    } else if (!strcmp(key, "memory")) {
      if (!(memory = parse_size(value))) return OS_E_BAD_MODULE;
    } else if (!strcmp(key, "stack")) {
      if (!(stack = parse_size(value))) return OS_E_BAD_MODULE;
    } else if (!strcmp(key, "priority")) {
      priority = strtoul(value, nullptr, 10);
      if (priority < 1 || priority > 10) return OS_E_BAD_MODULE;
    } else if (!strcmp(key, "start")) {
      at_boot = !strcmp(value, "boot");
      if (!at_boot && strcmp(value, "need")) return OS_E_BAD_MODULE;
    } else if (!strcmp(key, "restart")) {
      restart = !strcmp(value, "always");
      if (!restart && strcmp(value, "never")) return OS_E_BAD_MODULE;
    } else if (!strcmp(key, "place")) {
      internal = !strcmp(value, "internal");
      if (!internal && strcmp(value, "external")) return OS_E_BAD_MODULE;
    } else if (strcmp(key, "right") && strcmp(key, "about") && strcmp(key, "theme")) {  // тему читает служба programs, ядру она не нужна
      return OS_E_BAD_MODULE;
    }
  }
  if (!*name || !kind || !version) return OS_E_BAD_MODULE;
  if (internal && kind != OS_KIND_DRIVER) return OS_E_BAD_MODULE;  // память программ и служб — только PSRAM
  *error = nullptr;
  return OS_OK;
}

bool Description::has_right(const char* right) const {
  const uint32_t length = strlen(right);
  for (const char* line = text; line && *line; ) {
    // Слова здесь разделяет то же, что и в parse(): пробел или табуляция.
    if (!strncmp(line, "right", 5) && (line[5] == ' ' || line[5] == '\t') && !strncmp(line + 6, right, length) && strchr(" \t\r\n", line[6 + length])) return true;
    line = strchr(line, '\n');
    if (line) ++line;
  }
  return false;
}

bool Description::may_open(const char* interface_name) const {
  for (int i = 0; i < need_count; ++i) if (!strcmp(needs[i].name, interface_name)) return true;
  return false;
}

// Права модуля из пакета ОС — те, что в его описании: пакет собран вместе с ядром. А программа с диска пишет себе описание сама,
// поэтому ей нужно ещё и согласие того, кто её запустил.
bool Module::allowed(const char* right) const {
  if (!description.has_right(right)) return false;
  if (listed) return true;
  const uint32_t length = strlen(right);
  for (const char* word = granted; word; word = strchr(word, ' ')) {
    if (*word == ' ') ++word;
    if (!strncmp(word, right, length) && (!word[length] || word[length] == ' ')) return true;
  }
  return false;
}

void module_delete(Module* module) {
  heap_caps_free(module->description.text);
  heap_caps_free(module->place);
  destroy(module);
}

int module_from_file(const Memory& file, bool listed, Module** result, const char** error) {
  uint32_t offset, size;
  *error = "not a module of this OS";
  if (!elf_section(file, ".osmodule", &offset, &size) || !size || size > 4096) return OS_E_BAD_MODULE;
  char* const text = static_cast<char*>(heap_caps_malloc(size, MALLOC_CAP_SPIRAM));
  Module* const module = text ? make<Module>(true) : nullptr;   // описаний десятки, а внутренней памяти мало
  int status = OS_E_BAD_MODULE;
  if (!module) {
    *error = "out of memory";
    status = OS_E_NO_MEMORY;
  } else if (copy(kernel_memory(text, size), 0, file, offset, size) == Copied) {
    status = module->description.parse(text, size, error);
  }
  heap_caps_free(text);
  if (status == OS_OK) *result = module;
  else if (module) module_delete(module);
  return status;
}

// ---- Таблицы ----

Port* find_port(const char* interface_name) {
  for (int i = 0; i < interface_count; ++i) if (!strcmp(interfaces[i]->name, interface_name)) return interfaces[i];
  return nullptr;
}

Module* module_at(uint32_t index) {
  Module* module = modules;
  while (module && index--) module = module->next;
  return module;
}

bool name_is_taken(const char* name) {
  for (const Module* module = modules; module; module = module->next) {
    if (module->description.kind != OS_KIND_PROGRAM && !strcmp(module->description.name, name)) return true;
  }
  return false;
}

void modules_changed() { if (manager) xTaskNotifyGive(manager); }

void module_needed(Port* port) {
  Module* const module = port->module;
  if (!module || module->state != Module::Idle) return;
  module->state = Module::Waiting;
  for (Port* own : module->ports) if (own && own->state == Port::Idle) own->state = Port::Starting;
  modules_changed();
}

static void set_ports(Module* module, Port::State state) {
  for (Port* port : module->ports) {
    if (!port) continue;
    if (state == Port::Failed) port_fail(port);
    else if (!port->owner) port->state = state;
  }
}

// Модуль не работает. pause — через сколько микросекунд попробовать снова; Module::never — причина сама не пройдёт. Под замком.
constexpr int64_t retry_pause = 30'000'000;
static void fail(Module* module, const char* why, int64_t pause = Module::never) {
  module->state = Module::Failed;
  module->start_after = pause == Module::never ? pause : esp_timer_get_time() + pause;
  set_ports(module, Port::Failed);
  snprintf(module->note, sizeof module->note, "not running: %s", why);
  module->note_is_error = true;
  modules_changed();
}

void module_process_ended(Process* process) {
  Module* const module = process->module;
  if (!module->listed) {  // программа с диска: описание больше не нужно
    module_delete(module);
    return;
  }
  module->state = Module::Idle;
  const bool program = module->description.kind == OS_KIND_PROGRAM;
  const bool clean = process->exit.reason != OS_EXIT_FAULT && process->exit.reason != OS_EXIT_HUNG && (program || (!process->exit.code && module->served));
  module->served = false;
  if (clean) {  // закончил сам: снова запустится, когда понадобится
    set_ports(module, Port::Idle);
    for (Port* port : module->ports) {
      if (!port) continue;
      port->ready.wake_all();             // кто ждёт — попросит запустить снова
      if (port->calls) module_needed(port);  // а чей вызов уже стоит в очереди, тот попросить не может
    }
    return;
  }
  if (!module->description.restart) { fail(module, "stopped after an error"); return; }
  constexpr int64_t calm = 10'000'000;  // проработал десять секунд — это уже не «падает сразу», счёт заново
  constexpr int crash_limit = 5;
  const int64_t now = esp_timer_get_time();
  module->crashes = now - module->started_at > calm ? 1 : module->crashes + 1;
  if (module->crashes > crash_limit) {
    // Совсем службу не бросаем: ронять её могла программа, а программу снимут. Следующая попытка — через полминуты, потом всё реже.
    const int again = module->crashes - crash_limit - 1;
    fail(module, "crashes right after every start, will be tried again later", retry_pause << (again < 4 ? again : 4));
    return;
  }
  module->start_after = now + (module->crashes - 1) * 200'000;  // первый раз — сразу, потом всё реже
  module->state = Module::Waiting;
  set_ports(module, Port::Starting);
  snprintf(module->note, sizeof module->note, "restarting (%d)", module->crashes);
  module->note_is_error = false;
}

// ---- Запуск по описаниям ----

static bool suits(const Need& need, const Need& offer) {  // старшая версия та же, младшая не меньше
  return !strcmp(need.name, offer.name) && need.major == offer.major && offer.minor >= need.minor;
}

static const Need* offer_for(const Need& need, const Port* port) {
  if (!port) return nullptr;
  const Description& provider = port->module->description;
  for (int i = 0; i < provider.provide_count; ++i) if (suits(need, provider.provides[i])) return &provider.provides[i];
  return nullptr;
}

bool needs_others(const Description& description, const Module* module) {
  for (int i = 0; i < description.need_count; ++i) {
    const Port* const port = find_port(description.needs[i].name);
    if (port && port->module != module) return true;
  }
  return false;
}

const Need* missing_need(const Description& description) {
  for (int i = 0; i < description.need_count; ++i) {
    const Need& need = description.needs[i];
    if (!need.optional && !offer_for(need, find_port(need.name))) return &need;
  }
  return nullptr;
}

// Чего ещё не хватает модулю. Под замком. Возвращает true, если запускать можно.
static bool prepared(Module* module) {
  const Description& d = module->description;
  bool ready = true;
  for (int i = 0; i < d.need_count; ++i) {
    const Need& need = d.needs[i];
    Port* const port = find_port(need.name);
    const Need* const offer = offer_for(need, port);
    if (!offer || port->state == Port::Failed) {
      if (need.optional) continue;
      char why[96];
      snprintf(why, sizeof why, "needs %s %u.%u: %s", need.name, need.major, need.minor,
               !port ? "absent" : !offer ? "only another version is present" : "its module is not running");
      fail(module, why, offer && port->module->start_after != Module::never ? retry_pause : Module::never);
      return false;
    }
    module_needed(port);
    if (port->state != Port::Ready && !need.optional) ready = false;
  }
  return ready;
}

// Файл модуля в PSRAM — только на время запуска. Держать пакет отображённым в память нельзя: пока
// отображена хоть одна страница flash, ESP-IDF на время каждой записи останавливает оба ядра процессора.
static const esp_partition_t* pack;
class ModuleFile {
 public:
  ModuleFile(uint32_t offset, uint32_t size, uint32_t crc) : data_(static_cast<uint8_t*>(heap_caps_malloc(size, MALLOC_CAP_SPIRAM))), size_(size) {
    good_ = data_ && esp_partition_read(pack, offset, data_, size) == ESP_OK && esp_rom_crc32_le(0, data_, size) == crc;
  }
  ~ModuleFile() { heap_caps_free(data_); }
  ModuleFile(const ModuleFile&) = delete;
  bool good() const { return good_; }
  Memory memory() const { return kernel_memory(data_, size_); }

 private:
  uint8_t* data_;
  uint32_t size_;
  bool good_;
};

static int start_driver(Module* module, const Memory& file) {
  uint32_t entry;
  const int loaded = elf_load_driver(file, module->description.internal, module->description.name, &entry);
  return loaded == OS_OK ? reinterpret_cast<int (*)()>(entry)() : loaded;
}

static Module* starting_driver;  // чей driver_start() сейчас работает: по нему os_driver_provide() узнаёт хозяина

static void start(Module* module) {
  int status;
  module->started_at = esp_timer_get_time();
  const ModuleFile file(module->file_offset, module->file_size, module->file_crc);
  if (!file.good()) {
    status = OS_E_IO;
  } else if (module->description.kind == OS_KIND_DRIVER) {
    starting_driver = module;
    status = start_driver(module, file.memory());
    starting_driver = nullptr;
    ++module->starts;
  } else {
    status = Process::start(module, file.memory(), {}, nullptr);
  }
  if (status < 0) {
    char why[64];
    snprintf(why, sizeof why, "failed to start, error %d", status);
    const bool may_pass = module->description.kind != OS_KIND_DRIVER && (status == OS_E_NO_MEMORY || status == OS_E_IO);
    Guard guard(kernel);
    fail(module, why, may_pass ? retry_pause : Module::never);
    return;
  }
  const uint32_t v = module->description.version;
  ESP_LOGI(tag, "[%s] %lu.%lu.%lu started", module->description.name, v >> 16, v >> 8 & 255, v & 255);
}

// Кольцо зависимостей: все ждут друг друга, и никто не запускается. Под замком.
static void find_ring() {
  for (Module* module = modules; module; module = module->next) {
    if (module->state != Module::Waiting) continue;
    Module* at = module;
    for (int steps = 0; at && steps < 64; ++steps) {
      Module* blocker = nullptr;
      const Description& d = at->description;
      for (int i = 0; i < d.need_count && !blocker; ++i) {
        Port* const port = find_port(d.needs[i].name);
        if (port && !d.needs[i].optional && port->state != Port::Ready && port->module->state == Module::Waiting) blocker = port->module;
      }
      at = blocker;
      if (at == module) { fail(module, "modules need each other in a circle"); return; }
    }
  }
}

// Написать в журнал то, что модули накопили под замком.
static void print_notes() {
  for (Module* module = modules; module; module = module->next) {  // таблица после запуска не меняется
    char note[sizeof module->note];
    kernel.lock();
    memcpy(note, module->note, sizeof note);
    module->note[0] = 0;
    const bool error = module->note_is_error;
    kernel.unlock();
    if (!note[0]) continue;
    if (error) ESP_LOGE(tag, "[%s] %s", module->description.name, note);
    else ESP_LOGW(tag, "[%s] %s", module->description.name, note);
  }
}

static void manage(void*) {
  for (;;) {
    print_notes();
    Module* chosen = nullptr;
    TickType_t pause = portMAX_DELAY;
    kernel.lock();
    find_ring();
    const int64_t now = esp_timer_get_time();
    for (Module* module = modules; module && !chosen; module = module->next) {
      if (module->state == Module::Failed && module->start_after <= now) {  // срок новой попытки
        module->state = Module::Waiting;
        set_ports(module, Port::Starting);
      }
      const bool later = module->state == Module::Failed && module->start_after != Module::never;
      if (module->state != Module::Waiting && !later) continue;
      if (module->start_after > now) {
        const TickType_t left = pdMS_TO_TICKS((module->start_after - now) / 1000) + 1;
        if (left < pause) pause = left;
      } else if (prepared(module)) {
        chosen = module;
        chosen->state = Module::Running;
      }
    }
    kernel.unlock();
    if (chosen) start(chosen);
    else ulTaskNotifyTake(pdTRUE, pause);
  }
}

// ---- Пакет модулей ----

constexpr uint32_t pack_limit = 128;  // модулей

static void add_module(const os_pack_entry& entry) {
  const ModuleFile file(entry.offset, entry.size, entry.crc);
  const char* error = "file is damaged";
  Module* module = nullptr;
  if (!file.good() || module_from_file(file.memory(), true, &module, &error) != OS_OK) { ESP_LOGE(tag, "[%.24s] skipped: %s", entry.name, error); return; }
  module->file_offset = entry.offset;
  module->file_size = entry.size;
  module->file_crc = entry.crc;
  module->listed = true;
  const Description& d = module->description;
  Module** last = &modules;
  for (; *last; last = &(*last)->next) {
    if (!strcmp((*last)->description.name, d.name)) { ESP_LOGE(tag, "[%s] skipped: this module is already present", d.name); return; }
  }
  for (int i = 0; i < d.provide_count; ++i) {
    const bool full = interface_count == interface_limit;
    if (full || find_port(d.provides[i].name)) {
      ESP_LOGE(tag, "[%s] interface %s %s", d.name, d.provides[i].name, full ? "is one too many for this OS" : "is already provided by another module");
      continue;
    }
    Port* const port = make<Port>();
    if (!port) continue;
    memcpy(port->name, d.provides[i].name, sizeof port->name);
    port->module = module;
    port->for_programs = d.kind != OS_KIND_DRIVER || d.provides[i].for_programs;
    module->ports[i] = port;
    interfaces[interface_count++] = port;
  }
  if (d.at_boot) { module->state = Module::Waiting; set_ports(module, Port::Starting); }
  *last = module;
}

void modules_begin() {
  // Пакетов во flash два, как и слотов ядра: ядро из app0 берёт mods0, ядро из app1 — mods1. Поэтому
  // обновление меняет ядро и модули вместе и вместе же возвращается назад.
  const esp_partition_t* const running = esp_ota_get_running_partition();
  const char* const label = running && running->subtype == ESP_PARTITION_SUBTYPE_APP_OTA_1 ? "mods1" : "mods0";
  pack = esp_partition_find_first(ESP_PARTITION_TYPE_ANY, ESP_PARTITION_SUBTYPE_ANY, label);
  EXT_RAM_BSS_ATTR static struct { os_pack header; os_pack_entry entries[pack_limit]; } start;
  const os_pack& header = start.header;
  const os_pack_entry* const entries = start.entries;
  constexpr uint32_t checked = offsetof(os_pack, version);  // отсюда считается контрольная сумма
  if (!pack || esp_partition_read(pack, 0, &start, sizeof header) != ESP_OK || memcmp(header.magic, OS_PACK_MAGIC, sizeof header.magic) ||
      header.count > pack_limit || header.size > pack->size ||
      esp_partition_read(pack, sizeof header, start.entries, header.count * sizeof *entries) != ESP_OK ||
      esp_rom_crc32_le(0, reinterpret_cast<const uint8_t*>(&start) + checked, sizeof header - checked + header.count * sizeof *entries) != header.crc) {
    ESP_LOGE(tag, "no module package in partition %s", label);
    return;
  }
  ESP_LOGI(tag, OS_TITLE " %.*s, build %08lX, from %s", OS_VERSION_SIZE - 1, header.version, header.build, label);
  for (uint32_t i = 0; i < header.count; ++i) {
    if (entries[i].offset > header.size || entries[i].size > header.size - entries[i].offset) continue;
    add_module(entries[i]);  // ничего ещё не запущено, замок ядра не нужен
  }
  xTaskCreate(manage, "modules", 6144, nullptr, 18, &manager);
}

}  // namespace os

using namespace os;

extern "C" int os_driver_provide(const char* interface_name, os_driver_handler handler, void* context) {
  Guard guard(kernel);
  Port* const port = find_port(interface_name);
  if (!port || !starting_driver || port->module != starting_driver) return OS_E_DENIED;
  port->handler = handler;
  port->context = context;
  port->state = Port::Ready;
  port->ready.wake_all();
  modules_changed();
  return OS_OK;
}

extern "C" void os_driver_log(int level, const char* text) {
  if (level == OS_LOG_ERROR) ESP_LOGE("driver", "%s", text);
  else if (level == OS_LOG_WARNING) ESP_LOGW("driver", "%s", text);
  else ESP_LOGI("driver", "%s", text);
}
