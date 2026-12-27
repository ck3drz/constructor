#pragma once
#include <Arduino.h>
#include <Servo.h>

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
class arrow {
    public:
        arrow(uint8_t servoPin, uint8_t strPosAddr, uint8_t trnPosAddr, uint8_t eeprom_address,
              uint16_t switchingDelay = 1000, uint8_t switchingFade = 20, uint8_t switchingGrade = 1);

        // Загрузить позиции и состояние из EEPROM
        void begin();
        // Перечитать позиции из EEPROM после их изменения программатором
        void updateAngles();

        void switchStraight();
        void switchTurning();
        // Остановить перевод и отключить сервопривод без записи в EEPROM
        void stop();

        // 0 - покой, 1 - перевод/удержание в положение "+" (прямо), 2 - в положение "-" (по отклонению)
        uint8_t state() const;
        bool isSwitching() const;
        // Текущий угол стрелки
        uint8_t angle() const;

    private:
        void moveTo(uint8_t target, uint8_t targetState, uint8_t eepromValue);
        // Подключение/запись/отключение сервопривода (Servo или PCA9685)
        void attachMotor();
        void writeMotor(uint8_t angle);
        void detachMotor();
        bool isPca() const;
        uint8_t pcaChannel() const;

        Servo _motor;
        // Пин подключения сервопривода
        uint8_t _servoPin;
        // Адрес EEPROM с положением "+"
        uint8_t _strPosAddr;
        // Адрес EEPROM с положением "-"
        uint8_t _trnPosAddr;
        // Позиция для положения "+" (прямо)
        uint8_t _straightPosition;
        // Позиция для положения "-" (по отклонению)
        uint8_t _turningPosition;
        // Задержка перед отключением сервопривода после прихода в позицию, мс
        uint16_t _switchingDelay;
        // Интервал между шагами перевода, мс
        uint8_t _switchingFade;
        // Угол одного шага перевода
        uint8_t _switchingGrade;
        // Текущий угол стрелки
        uint8_t _angle;
        // Текущее состояние: 0 - покой, 1 - прямо, 2 - по отклонению
        uint8_t _state;
        // Адрес EEPROM, в который сохраняется положение стрелки: 1 - прямо, 0 - по отклонению
        uint8_t _eeprom_address;
        // Время последнего изменения градуса (в т.ч. в течение перевода)
        uint32_t _lastSwitched;
        // Время последнего полного изменения положения стрелки
        uint32_t _lastTurned;
        // Время прихода в целевую позицию (для задержки отключения сервопривода)
        uint32_t _arrivedAt;
};
