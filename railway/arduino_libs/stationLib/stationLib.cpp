#include "stationLib.h"
#include <EEPROM.h>

/*
    params:
        servoPin - пин подключения сервопривода
        strPosAddr - адрес EEPROM, в котором хранится положение по "+"
        trnPosAddr - адрес EEPROM, в котором хранится положение по "-"
        eeprom_address - адрес EEPROM, в который сохраняется положение стрелки (1 - прямо, 0 - по отклонению)
        switchingDelay - задержка перед отключением сервопривода после прихода в позицию, мс
        switchingFade - интервал между шагами перевода, мс
        switchingGrade - угол увеличения/уменьшения позиции при переборе
*/
arrow::arrow(uint8_t servoPin, uint8_t strPosAddr, uint8_t trnPosAddr, uint8_t eeprom_address,
             uint16_t switchingDelay, uint8_t switchingFade, uint8_t switchingGrade) :
    _servoPin(servoPin),
    _strPosAddr(strPosAddr),
    _trnPosAddr(trnPosAddr),
    _straightPosition(0),
    _turningPosition(0),
    _switchingDelay(switchingDelay),
    _switchingFade(switchingFade ? switchingFade : 1),
    _switchingGrade(switchingGrade ? switchingGrade : 1),
    _angle(0),
    _state(0),
    _eeprom_address(eeprom_address),
    _lastSwitched(0),
    _lastTurned(0),
    _arrivedAt(0) {
    begin();
}

/*
Загружает позиции из EEPROM и восстанавливает текущий угол по сохранённому состоянию.
Вызывать в setup() после инициализации EEPROM (до начала управления стрелкой).
*/
void arrow::begin() {
    EEPROM.get(_strPosAddr, _straightPosition);
    EEPROM.get(_trnPosAddr, _turningPosition);
    _angle = (EEPROM.read(_eeprom_address) == 0) ? _turningPosition : _straightPosition;
    _state = 0;
}

/*
Перечитывает позиции из EEPROM после изменения углов программатором.
*/
void arrow::updateAngles() {
    EEPROM.get(_strPosAddr, _straightPosition);
    EEPROM.get(_trnPosAddr, _turningPosition);
}

/*
Перевод стрелки из текущего положения в _straightPosition с шагом _switchingGrade
раз в _switchingFade мс. Не блокирует выполнение, вызывать в loop().
*/
void arrow::switchStraight() {
    moveTo(_straightPosition, 1, 1);
}

/*
Перевод стрелки из текущего положения в _turningPosition с шагом _switchingGrade
раз в _switchingFade мс. Не блокирует выполнение, вызывать в loop().
*/
void arrow::switchTurning() {
    moveTo(_turningPosition, 2, 0);
}

/*
Останавливает перевод и отключает сервопривод без записи в EEPROM.
Используется для безопасного перехода в режим программирования.
*/
void arrow::stop() {
    _motor.detach();
    _state = 0;
}

/*
Общий неблокирующий перевод: один шаг за вызов, но не чаще _switchingFade мс.
После прихода в цель положение сохраняется в EEPROM, сервопривод удерживается
_switchingDelay мс и отключается.
*/
void arrow::moveTo(uint8_t target, uint8_t targetState, uint8_t eepromValue) {
    uint32_t now = millis();

    // Уже в целевой позиции
    if (_angle == target) {
        if (_state == 0) {
            return;
        }
        if (_state != targetState) {
            // Позиции совпали, но цель другая (например, straightPosition == turningPosition)
            _state = targetState;
            _arrivedAt = now;
            EEPROM.update(_eeprom_address, eepromValue);
        }
        if ((uint32_t)(now - _arrivedAt) >= _switchingDelay) {
            _motor.detach();
            _state = 0;
            _lastSwitched = now;
        }
        return;
    }

    // Начало перевода: подключаем сервопривод и выставляем текущий угол
    if (_state == 0) {
        _motor.attach(_servoPin);
        _motor.write(_angle);
        // первый шаг выполняем сразу
        _lastSwitched = now - (uint32_t)_switchingFade;
    }

    _state = targetState;

    // Ждём интервал плавности между шагами
    if ((uint32_t)(now - _lastSwitched) < _switchingFade) {
        return;
    }
    _lastSwitched = now;

    uint8_t remaining = (_angle < target) ? (uint8_t)(target - _angle) : (uint8_t)(_angle - target);
    if (remaining <= _switchingGrade) {
        _angle = target;
    } else if (_angle < target) {
        _angle += _switchingGrade;
    } else {
        _angle -= _switchingGrade;
    }
    _motor.write(_angle);

    if (_angle == target) {
        EEPROM.update(_eeprom_address, eepromValue);
        _lastTurned = now;
        _arrivedAt = now;

        if (_switchingDelay == 0) {
            _motor.detach();
            _state = 0;
        }
    }
}

uint8_t arrow::state() const {
    return _state;
}

bool arrow::isSwitching() const {
    return _state != 0;
}

uint8_t arrow::angle() const {
    return _angle;
}
