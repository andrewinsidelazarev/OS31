/* Кодек SBC из ESP-IDF для сверки: сжать и разобрать один кадр. */
#include <string.h>
#include "common/bt_target.h"
#include "sbc_encoder.h"
#include "oi_codec_sbc.h"

static SBC_ENC_PARAMS encoder;
static OI_CODEC_SBC_DECODER_CONTEXT decoder;
static OI_UINT32 decoder_data[CODEC_DATA_WORDS(2, SBC_CODEC_FAST_FILTER_BUFFERS)];

__declspec(dllexport) void ref_encoder(int rate, int blocks, int mode, int snr, int bands, int bitpool) {
  memset(&encoder, 0, sizeof encoder);
  encoder.s16SamplingFreq = rate;
  encoder.s16ChannelMode = mode;
  encoder.s16NumOfSubBands = bands;
  encoder.s16NumOfBlocks = blocks;
  encoder.s16AllocationMethod = snr;
  encoder.u16BitRate = 1000;
  SBC_Encoder_Init(&encoder);
  encoder.s16BitPool = bitpool;
}
__declspec(dllexport) int ref_encode(const int16_t* sound, uint8_t* out) {
  memcpy(encoder.as16PcmBuffer, sound, encoder.s16NumOfBlocks * encoder.s16NumOfSubBands * encoder.s16NumOfChannels * 2);
  encoder.pu8Packet = out;
  SBC_Encoder(&encoder);
  return encoder.u16PacketLength;
}
__declspec(dllexport) void ref_decoder(void) { OI_CODEC_SBC_DecoderReset(&decoder, decoder_data, sizeof decoder_data, 2, 2, FALSE, FALSE); }
__declspec(dllexport) int ref_decode(const uint8_t* data, uint32_t size, int16_t* out) {
  const OI_BYTE* from = data;
  OI_UINT32 left = size, bytes = 16 * 8 * 2 * 2;
  const OI_STATUS status = OI_CODEC_SBC_DecodeFrame(&decoder, &from, &left, out, &bytes);
  return status ? -(int)status : (int)bytes;
}
void OI_AssertFail(char* file, int line, char* reason) { (void)file; (void)line; (void)reason; }
