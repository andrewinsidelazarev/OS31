#include "song.hpp"
#include "env.hpp"

namespace evo {

uint8_t Song::fail(uint8_t error) {
  env::print(env::Warning, "music: %s", result_text(error));
  view_.state = SOUND_IS_FAILED;
  view_.error = error;
  return error;
}

}  // namespace evo
