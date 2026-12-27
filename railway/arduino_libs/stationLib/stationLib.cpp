#include "stationLib.h"
#include <EEPROM.h>
#include <Wire.h>

namespace {
// PCA9685: до 4 модулей по 16 каналов (адреса 0x40..0x43).
// Виртуальный пин сервопривода >= 64 означает канал PCA9685 (пин - 64).
const uint8_t PCA_PIN_BASE = 64;
const uint8_t PCA_MODULES = 4;
const uint8_t PCA_BASE_ADDRESS = 0x40;
bool pca_inited[PCA_MODULES] = {false, false, false, false};

void pcaWriteReg(uint8_t address, uint8_t reg, uint8_t value) {
    Wire.beginTransmission(address);
    Wire.write(reg);
    Wire.write(value);
    Wire.endTransmission();
}

void pcaInitModule(uint8_t module) {
    if (module >= PCA_MODULES || pca_inited[module]) return;
    Wire.begin();
    uint8_t address = PCA_BASE_ADDRESS + module;
    // MODE1: SLEEP + AUTO_INCREMENT, затем PRESCALE на 50 Гц (25 МГц / 4096 / 50 - 1)
    pcaWriteReg(address, 0x00, 0x30);
    pcaWriteReg(address, 0xFE, 121);
    pcaWriteReg(address, 0x00, 0x20);
    delay(5);
    pcaWriteReg(address, 0x00, 0xA0); // RESTART + AUTO_INCREMENT
    pca_inited[module] = true;
}

void pcaWriteChannel(uint8_t channel, uint16_t off) {
    uint8_t module = channel / 16;
    if (module >= PCA_MODULES) return;
    uint8_t ch = channel % 16;
    pcaInitModule(module);
    uint8_t address = PCA_BASE_ADDRESS + module;
    Wire.beginTransmission(address);
    Wire.write(0x06 + 4 * ch); // LEDn_ON_L
    Wire.write(0);             // ON_L
    Wire.write(0);             // ON_H
    Wire.write(off & 0xFF);    // OFF_L
    Wire.write(off >> 8);      // OFF_H
    Wire.endTransmission();
}

uint16_t pcaAngleToOff(uint8_t angle) {
    // Импульс 1000..2000 мкс при периоде 20 мс (4096 отсчётов): 205..410
    return 205 + (uint16_t)(((uint32_t)angle * 205) / 180);
}
} // namespace

bool arrow::isPca() const {
    return _servoPin >= PCA_PIN_BASE;
}

uint8_t arrow::pcaChannel() const {
    return _servoPin - PCA_PIN_BASE;
}

void arrow::attachMotor() {
    if (isPca()) {
        pcaWriteChannel(pcaChannel(), pcaAngleToOff(_angle));
    } else {
        _motor.attach(_servoPin);
    }
}

void arrow::writeMotor(uint8_t angle) {
    if (isPca()) {
        pcaWriteChannel(pcaChannel(), pcaAngleToOff(angle));
    } else {
        _motor.write(angle);
    }
}

void arrow::detachMotor() {
    if (isPca()) {
        pcaWriteChannel(pcaChannel(), 0);
    } else {
        _motor.detach();
    }
}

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
    detachMotor();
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
            detachMotor();
            _state = 0;
            _lastSwitched = now;
        }
        return;
    }

    // Начало перевода: подключаем сервопривод и выставляем текущий угол
    if (_state == 0) {
        attachMotor();
        writeMotor(_angle);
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
    writeMotor(_angle);

    if (_angle == target) {
        EEPROM.update(_eeprom_address, eepromValue);
        _lastTurned = now;
        _arrivedAt = now;

        if (_switchingDelay == 0) {
            detachMotor();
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
