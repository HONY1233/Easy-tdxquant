package com.hony.easytdx

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.Json
import kotlinx.serialization.decodeFromString

class BridgeException(val type: String, message: String) : Exception(message)

object RpcCodec {
    val json = Json {
        ignoreUnknownKeys = true
        isLenient = true
        explicitNulls = false
        coerceInputValues = true
    }

    private fun parseEnvelope(text: String): JsonObject {
        val element = try {
            json.parseToJsonElement(text)
        } catch (error: Throwable) {
            throw BridgeException("BridgeError", "invalid native response: ${error.message}")
        }
        return element as? JsonObject
            ?: throw BridgeException("BridgeError", "native response is not a JSON object")
    }

    private fun errorFrom(root: JsonObject): BridgeException {
        val error = root["error"] as? JsonObject
        val type = (error?.get("type") as? JsonPrimitive)?.contentOrNull ?: "EtdxError"
        val message = (error?.get("message") as? JsonPrimitive)?.contentOrNull ?: "未知错误"
        return BridgeException(type, message)
    }

    private fun requireOk(root: JsonObject) {
        val ok = (root["ok"] as? JsonPrimitive)?.booleanOrNull ?: false
        if (!ok) throw errorFrom(root)
    }

    fun open(text: String): Long {
        val root = parseEnvelope(text)
        requireOk(root)
        val result = root["result"] as? JsonObject
        val handle = (result?.get("handle") as? JsonPrimitive)?.longOrNull
        return handle ?: throw BridgeException("BridgeError", "nativeOpen did not return a handle")
    }

    fun call(text: String): JsonElement {
        val root = parseEnvelope(text)
        requireOk(root)
        return root["result"] ?: JsonNull
    }

    fun close(text: String) {
        val root = parseEnvelope(text)
        requireOk(root)
    }

    inline fun <reified T> decode(text: String): T =
        json.decodeFromJsonElement<T>(call(text))
}

@Serializable
data class WatchItem(
    val code: String,
    val name: String = "",
)

@Serializable
data class AppSettings(
    val endpoints: List<String> = emptyList(),
    val timeoutMs: Long = 8000L,
    val poolSize: Int = 2,
    val heartbeatIntervalMs: Long = 30000L,
    val watchlist: List<WatchItem> = emptyList(),
)

@Serializable
data class QuoteLevelDto(
    val price: Double = 0.0,
    val volume: Long = 0L,
    val price_delta_raw: Long = 0L,
)

@Serializable
data class SnapshotDto(
    val exchange: String = "",
    val market_id: Int = 0,
    val code: String = "",
    val last_price: Double = 0.0,
    val open_price: Double = 0.0,
    val high_price: Double = 0.0,
    val low_price: Double = 0.0,
    val pre_close_price: Double = 0.0,
    val total_hand: Long = 0L,
    val current_hand: Long = 0L,
    val inside_dish: Long = 0L,
    val outer_disc: Long = 0L,
    val amount: Double = 0.0,
    val active1: Int? = null,
    val buy_levels: List<QuoteLevelDto> = emptyList(),
    val sell_levels: List<QuoteLevelDto> = emptyList(),
) {
    val fullCode: String get() = exchange + code
    val change: Double get() = if (pre_close_price > 0.0) last_price - pre_close_price else 0.0
    val changePct: Double get() = if (pre_close_price > 0.0) change / pre_close_price * 100.0 else 0.0
}

@Serializable
data class SecurityDto(
    val exchange: String = "",
    val market_id: Int = 0,
    val code: String = "",
    val name: String = "",
    val multiple: Long = 0L,
    val decimal: Int = 2,
    val previous_close_price: Double = 0.0,
    val category: String = "",
    val board: String = "",
) {
    val fullCode: String get() = exchange + code
}

@Serializable
data class BarDto(
    val time: String? = null,
    val open: Double? = null,
    val close: Double? = null,
    val high: Double? = null,
    val low: Double? = null,
    val volume_lots: Double? = null,
    val amount: Double? = null,
)

@Serializable
data class BarsResponseDto(
    val exchange: String = "",
    val code: String = "",
    val period_name: String = "",
    val adjust_mode: String = "",
    val start: Int = 0,
    val request_count: Int = 0,
    val bars: List<BarDto> = emptyList(),
) {
    val fullCode: String get() = exchange + code
}

@Serializable
data class MinutePointDto(
    val index: Int? = null,
    val time_label: String = "",
    val time: String? = null,
    val price: Double = 0.0,
    val avg_price: Double? = null,
    val volume: Double = 0.0,
)

@Serializable
data class MinuteSeriesDto(
    val exchange: String = "",
    val code: String = "",
    val trading_date: String? = null,
    val prev_close: Double? = null,
    val open_price: Double? = null,
    val points: List<MinutePointDto> = emptyList(),
) {
    val fullCode: String get() = exchange + code
}

@Serializable
data class TradeTickDto(
    val index: Int = 0,
    val absolute_index: Long = 0L,
    val time_label: String = "",
    val price: Double = 0.0,
    val volume: Double = 0.0,
    val order_count: Long = 0L,
    val side: String = "unknown",
    val event_kind: String = "trade",
    val status_raw: Int? = null,
    val auction_matched_volume: Double? = null,
    val auction_unmatched_signed_volume: Long? = null,
)

@Serializable
data class TradePageDto(
    val exchange: String = "",
    val code: String = "",
    val trading_date: String? = null,
    val start: Int = 0,
    val request_count: Int = 0,
    val ticks: List<TradeTickDto> = emptyList(),
) {
    val fullCode: String get() = exchange + code
}

@Serializable
data class AuctionPointDto(
    val index: Int? = null,
    val time_label: String = "",
    val price: Double = 0.0,
    val matched_volume: Double = 0.0,
    val unmatched_volume: Double = 0.0,
    val unmatched_signed_raw: Long? = null,
    val direction_raw: Int? = null,
)

@Serializable
data class AuctionSeriesDto(
    val exchange: String = "",
    val code: String = "",
    val trading_date: String? = null,
    val points: List<AuctionPointDto> = emptyList(),
)

@Serializable
data class CompanySectionDto(
    val name: String = "",
    val filename: String = "",
    val offset: Long = 0L,
    val length: Int = 0,
)

@Serializable
data class CompanyCategoryDto(
    val code: String = "",
    val sections: List<CompanySectionDto> = emptyList(),
)

@Serializable
data class CompanyContentDto(
    val code: String = "",
    val filename: String = "",
    val offset: Long = 0L,
    val requested_length: Int = 0,
    val decoding_had_errors: Boolean = false,
    val text: String = "",
)

@Serializable
data class F10CellDto(
    val name: String = "",
    val value: JsonElement? = null,
    val index: Int? = null,
)

@Serializable
data class F10TableDto(
    val key: String = "",
    val columns: List<JsonElement> = emptyList(),
    val rows: List<Map<String, JsonElement>> = emptyList(),
    val row_cells: List<List<F10CellDto>> = emptyList(),
)

@Serializable
data class F10ResponseDto(
    val entry: String = "",
    val error_code: JsonElement? = null,
    val result_sets: List<F10TableDto> = emptyList(),
    val raw: JsonElement? = null,
)

fun JsonElement?.asDisplayText(): String = when (this) {
    null, JsonNull -> ""
    is JsonPrimitive -> contentOrNull ?: toString()
    is JsonArray -> joinToString(", ") { it.asDisplayText() }
    is JsonObject -> entries.joinToString(", ") { (key, value) ->
        val text = value.asDisplayText()
        if (text.length > 80) "${key}=${text.take(80)}…" else "$key=$text"
    }
}
