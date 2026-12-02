export type State = "IDLE" | "CONNECTING" | "DIALING" | "RINGING" | "ACTIVE" | "HOLDING" | "DISCONNECTING" | "DISCONNECTED" | "ERROR" | "UNKNOWN";
export type Target = "PC" | "PHONE";
export type Sim = { id: string; label: string };
export type Call = {
  callId: string; direction: "INCOMING" | "OUTGOING" | "UNKNOWN"; state: State;
  contactName?: string; phoneNumber?: string; hiddenNumber: boolean; phoneAccountId?: string;
  connectedAt?: number; canHold: boolean; canControl: boolean; selectAccount: boolean;
  audioTarget: Target; disconnectCause?: string; muted: boolean;
};
export type Agent = {
  dialerRole: boolean; phonePermission: boolean; contactsPermission: boolean; shizukuReady: boolean;
  simAccounts: Sim[]; calls: Call[];
  model?: string; androidRelease?: string;
};
export type Audio = { callId: string; phase: "CONNECTING" | "RUNNING" | "ERROR"; error?: string; muted: boolean };
export type Phone = { agent: Agent | null; error: string | null; audio: Audio | null;
  connectionState?: string; transport?: string; controlRttMs?: number; lastConnectedAt?: number };
export type MicProcessing = {
  enabled: boolean; denoise: boolean; preampDb: number; gate: boolean; gateDb: number; autoGain: boolean;
};
export const micDefaults: MicProcessing = { enabled: false, denoise: false, preampDb: 0, gate: false, gateDb: -45, autoGain: false };
export type Settings = {
  inputId: string | null; outputId: string | null; preferredSim: string | null; transportId: number | null;
  rxGain: number; txGain: number; ringVolume: number; autoBridge: boolean; autoPhoneCalls: boolean; micOnStart: boolean;
  adbFallback: boolean; resumeAudio: boolean; micProcessing: MicProcessing;
};
export type Command = {
  type: string; callId?: string; number?: string; target?: Target; muted?: boolean;
  digit?: string; query?: string; offset?: number;
};
export type Contact = { id: number; name: string; number: string };
export type ContactPage = { contacts: Contact[]; nextOffset: number | null };

export const states: Record<State, string> = {
  IDLE: "Ожидание", CONNECTING: "Подключение", DIALING: "Ожидание ответа", RINGING: "Входящий вызов",
  ACTIVE: "Разговор", HOLDING: "На удержании", DISCONNECTING: "Завершение", DISCONNECTED: "Вызов завершён",
  ERROR: "Ошибка вызова", UNKNOWN: "Состояние уточняется",
};

const errors: Record<string, string> = {
  HOTKEY_INVALID: "Укажите комбинацию с Ctrl или Alt, например Ctrl+Alt+F9.",
  HOTKEY_DUPLICATE: "Эта комбинация уже назначена другому действию VOKS.",
  HOTKEY_UNAVAILABLE: "Комбинация занята другой программой или зарезервирована Windows.",
  HOTKEY_RELEASE_FAILED: "Windows не смогла освободить прежнюю комбинацию.",
  HOTKEY_SAVE_FAILED: "Не удалось сохранить горячие клавиши.",
  WINDOW_OPEN_FAILED: "Не удалось открыть главное окно VOKS.",
  AGENT_NOT_ARMED: "Разрешите подключение к ПК в VOKS Agent.",
  LAN_PAIR_REQUIRED: "Нужно один раз сопрячь телефон с ПК.",
  LAN_CONNECTION_FAILED: "Телефон недоступен в локальной сети.",
  LAN_CONNECTION_TIMEOUT: "Телефон не ответил по локальной сети.",
  LAN_TLS_REJECTED: "Не удалось подтвердить доверие к устройству. Проверьте сопряжение в Agent.",
  LAN_PAIR_TLS_FAILED: "Не удалось начать защищённое сопряжение. На телефоне нажмите «Сопрячь с ПК по Wi-Fi» и повторите попытку.",
  LAN_AUDIO_CONNECTION_FAILED: "Прервалась передача звука по локальной сети.",
  LAN_ADDRESS_INVALID: "Укажите локальный адрес телефона и порт из VOKS Agent.",
  LAN_PAIR_ALREADY_TRUSTED: "Телефон уже сопряжён.",
  LAN_PAIR_UNAVAILABLE: "Откройте сопряжение на телефоне и проверьте, что ПК и телефон в одной сети.",
  LAN_PAIR_CANCELLED: "Сопряжение отменено или истекло время подтверждения.",
  LAN_STORE_UNAVAILABLE: "Windows не смог открыть защищённое хранилище VOKS.",
  LAN_DPAPI_FAILED: "Windows не смог прочитать локальные ключи VOKS.",
  NO_AUTHORIZED_ADB_RECOVERY: "Откройте Shizuku на телефоне и запустите службу через беспроводную отладку.",
  WIRELESS_ADB_NOT_CONNECTED: "Телефон недоступен. Проверьте беспроводную отладку.",
  MULTIPLE_WIRELESS_DEVICES: "В сети несколько подключённых устройств. Укажите ID транспорта TECNO в настройках.",
  REMEMBERED_PHONE_MISMATCH: "Подключён другой экземпляр Agent. Укажите ID нужного телефона в настройках.",
  ADB_NOT_FOUND: "Windows не нашёл Android Platform Tools.",
  CONTROL_AUTH_FAILED: "Проверьте версию VOKS Agent и запустите службу подключения.",
  CONTROL_ALREADY_CONNECTED: "С телефоном уже соединён другой экземпляр Desktop.",
  CONTROL_CONNECTION_FAILED: "Не удалось подключиться к VOKS Agent.",
  CONTROL_NOT_CONNECTED: "Связь с VOKS Agent ещё не установлена.",
  CONTROL_RESPONSE_LOST: "Ответ телефона потерян. Проверьте состояние вызова перед повтором.",
  CONTROL_BUSY: "Предыдущая команда ещё выполняется.",
  COMMAND_EXPIRED: "Команда устарела. Обновите состояние и повторите действие.",
  DIALER_REQUIRED: "Выберите VOKS приложением телефона в Android.",
  PHONE_PERMISSION_REQUIRED: "Разрешите VOKS Agent управлять телефонными вызовами.",
  CONTACTS_PERMISSION_REQUIRED: "Для поиска разрешите доступ к контактам в VOKS Agent.",
  CONTACTS_UNAVAILABLE: "Android не вернул контакты. Номер можно ввести вручную.",
  SHIZUKU_UNAVAILABLE: "Shizuku недоступен. Звук остаётся на телефоне.",
  INVALID_NUMBER: "Введите номер телефона. Допустимы цифры, начальный плюс и пробелы или дефисы.",
  EMERGENCY_USE_PHONE: "Экстренные вызовы доступны на телефоне.",
  NO_SIM: "Android не обнаружил SIM-карту для звонков.",
  SELECT_SIM: "Выберите SIM-карту для звонка.",
  SIM_UNAVAILABLE: "Выбранная SIM-карта сейчас недоступна.",
  AIRPLANE_MODE: "На телефоне включён режим полёта.",
  NO_MOBILE_NETWORK: "На телефоне нет доступной мобильной сети.",
  CALL_ALREADY_PRESENT: "На телефоне уже есть вызов.",
  CALL_STATE_CHANGED: "Состояние вызова уже изменилось.",
  CALL_NOT_FOUND: "Этот вызов уже завершён.",
  CALL_LOCAL_ONLY: "Этим вызовом можно управлять на телефоне.",
  CALL_NOT_ACTIVE_FOR_PC: "Вызов больше не активен или звук уже переключён на телефон.",
  HOLD_UNSUPPORTED: "Оператор не разрешает удержание в этом вызове.",
  PC_AUDIO_BUSY: "ПК уже использует аудиомост другого вызова.",
  AUDIO_BRIDGE_BUSY: "Аудиомост занят. Повторите после его остановки.",
  SAVED_MICROPHONE_UNAVAILABLE: "Выбранный микрофон недоступен. Выберите доступное устройство в настройках звука.",
  SAVED_HEADPHONES_UNAVAILABLE: "Выбранные наушники недоступны. Выберите доступное устройство в настройках звука.",
  REQUIRES_ACTIVE_CELLULAR_CALL: "Android ещё не подготовил аудиомаршрут. Повторите подключение звука.",
  INVALID_PHONE_SETTINGS: "Проверьте настройки звука и подключения.",
  PHONE_SETTINGS_WRITE: "Windows не смог сохранить настройки VOKS.",
  CLIPBOARD_BUSY: "Буфер обмена занят. Попробуйте ещё раз.",
  INVALID_CLIPBOARD_NUMBER: "В буфере обмена нет номера телефона.",
  CALL_RESTRICTED: "Оператор ограничил вызов.",
  TELECOM_ERROR: "Android завершил операцию с ошибкой. Проверьте сеть и состояние звонка.",
  UNREACHABLE: "Абонент недоступен.",
  DIAL_TIMEOUT: "Android не сообщил состояние исходящего вызова. Проверьте телефон.",
  BUSY: "Линия занята.", REJECTED: "Вызов отклонён.", NO_ANSWER: "Ответа не было.",
  CANCELLED: "Вызов отменён.", REMOTE_BEFORE_CONNECT: "Вызов завершился до соединения.",
  REMOTE_HANGUP: "Собеседник завершил разговор.", LOCAL_HANGUP: "Вы завершили разговор.",
  CALL_ENDED: "Вызов завершён.", STOPPED: "Аудиомост остановлен.",
};

export function errorText(error: unknown): string {
  const code = String(error);
  const local: Record<string, string> = {
    PROFILE_UNAVAILABLE: "Не удалось открыть локальные данные VOKS.",
    PROFILE_WRITE_FAILED: "Не удалось сохранить данные VOKS.",
    PIN_NOT_FOUND: "Закреп уже удалён.",
    INVALID_AVATAR: "Не удалось проверить изображение аватара.",
    AVATAR_WRITE_FAILED: "Не удалось сохранить аватар.",
    INCOMING_WINDOW_UNAVAILABLE: "Не удалось открыть окно входящего вызова.",
    INCOMING_MONITOR_UNAVAILABLE: "Windows не вернул рабочую область монитора.",
    INCOMING_CALL_IN_PROGRESS: "Предпросмотр доступен после завершения входящего вызова.",
    INCOMING_CALL_CHANGED: "Входящий вызов уже изменился.",
    INVALID_INCOMING_SPEED: "Выберите доступную скорость анимации.",
    RECORD_FOLDER_REQUIRED: "Выберите папку для записей в настройках.",
    RECORD_FOLDER_UNAVAILABLE: "Папка для записей недоступна для записи.",
    RECORD_FOLDER_LOCAL_ONLY: "Выберите папку на локальном диске.",
    RECORD_BRIDGE_REQUIRED: "Запись доступна во время разговора со звуком на ПК.",
    RECORD_BUSY: "Предыдущая запись ещё сохраняется.",
    RECORD_START_FAILED: "Не удалось начать запись.",
    RECORD_WRITE_FAILED: "Ошибка записи на диск.",
    RECORD_ENCODING_FAILED: "Ошибка кодирования записи.",
    RECORD_QUEUE_FULL: "Запись остановлена. Диск или кодировщик не успевал сохранять звук.",
    RECORD_LINK_LOST: "Фрагмент до потери связи.",
    RECORD_ROUTE_CHANGED: "Фрагмент до переключения звука.",
    RECORD_PCM_GAPS: "В записи есть паузы из-за пропущенных аудиокадров.",
    RECORD_INTERRUPTED: "Предыдущий запуск VOKS завершился до сохранения записи.",
    RECORD_PARTIAL_RETAINED: "Незавершённый файл сохранён в папке записей.",
    RECORD_FILE_MISSING: "Файл записи недоступен. Возможно, он был перемещён.",
    RECORD_FILE_LIMIT: "Достигнут предел размера файла.",
    RECORD_NO_AUDIO: "Запись завершилась до поступления звука.",
    RECORD_DELETE_FAILED: "Не удалось удалить файл записи.",
    RECORD_OPEN_FAILED: "Не удалось открыть запись.",
  };
  if (local[code]) return local[code];
  return errors[code] ?? errors[code.split(/[./ ]/, 1)[0]] ?? `Ошибка VOKS (${code}).`;
}
