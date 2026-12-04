#!/bin/bash
# Script para simular diferentes condiciones de red
# Usa Traffic Control (tc) de Linux para agregar pérdida de paquetes, delay, y jitter

set -e

INTERFACE="lo"  # loopback para testing local, cambiar a eth0/wlan0 para testing real

# Colores para output
RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
NC='\033[0m' # No Color

show_help() {
    echo "Uso: $0 [opción]"
    echo ""
    echo "Opciones:"
    echo "  clean       - Limpia todas las reglas de tc (red normal)"
    echo "  light       - Pérdida ligera: 2% loss, 50ms delay, 10ms jitter"
    echo "  medium      - Pérdida media: 5% loss, 100ms delay, 20ms jitter"
    echo "  heavy       - Pérdida fuerte: 10% loss, 150ms delay, 30ms jitter"
    echo "  extreme     - Pérdida extrema: 20% loss, 200ms delay, 50ms jitter"
    echo "  4g-good     - Simula 4G bueno: 1% loss, 40ms delay, 15ms jitter"
    echo "  4g-bad      - Simula 4G malo: 8% loss, 120ms delay, 40ms jitter"
    echo "  status      - Muestra la configuración actual"
    echo "  custom      - Configuración personalizada (interactivo)"
    echo ""
    echo "Si no se especifica interfaz, usa: $INTERFACE"
    echo "Para especificar interfaz: INTERFACE=wlan0 $0 [opción]"
}

clean_tc() {
    echo -e "${YELLOW}Limpiando reglas de tc...${NC}"
    sudo tc qdisc del dev "$INTERFACE" root 2>/dev/null || true
    echo -e "${GREEN}✓ Red restaurada a condiciones normales${NC}"
}

apply_tc() {
    local loss=$1
    local delay=$2
    local jitter=$3
    local description=$4
    
    echo -e "${YELLOW}Aplicando: $description${NC}"
    echo "  - Pérdida de paquetes: ${loss}%"
    echo "  - Delay: ${delay}ms"
    echo "  - Jitter: ${jitter}ms"
    
    # Limpiar cualquier configuración previa
    clean_tc
    
    # Aplicar nueva configuración
    sudo tc qdisc add dev "$INTERFACE" root netem \
        loss "${loss}%" \
        delay "${delay}ms" "${jitter}ms" \
        distribution normal
    
    echo -e "${GREEN}✓ Configuración aplicada exitosamente${NC}"
    echo ""
    echo -e "${YELLOW}Para ver stats en tiempo real:${NC}"
    echo "  watch -n 1 'tc -s qdisc show dev $INTERFACE'"
    echo ""
    echo -e "${YELLOW}Para volver a la normalidad:${NC}"
    echo "  $0 clean"
}

show_status() {
    echo -e "${YELLOW}Estado actual de $INTERFACE:${NC}"
    tc qdisc show dev "$INTERFACE"
    echo ""
    echo -e "${YELLOW}Estadísticas:${NC}"
    tc -s qdisc show dev "$INTERFACE"
}

custom_config() {
    echo -e "${YELLOW}Configuración personalizada${NC}"
    read -p "Pérdida de paquetes (0-100%): " loss
    read -p "Delay base (ms): " delay
    read -p "Jitter (ms): " jitter
    
    apply_tc "$loss" "$delay" "$jitter" "Configuración personalizada"
}

# Verificar que tc está instalado
if ! command -v tc &> /dev/null; then
    echo -e "${RED}Error: 'tc' (traffic control) no está instalado${NC}"
    echo "Instalar con: sudo apt install iproute2"
    exit 1
fi

# Verificar que la interfaz existe
if ! ip link show "$INTERFACE" &> /dev/null; then
    echo -e "${RED}Error: Interfaz '$INTERFACE' no existe${NC}"
    echo "Interfaces disponibles:"
    ip -br link show
    exit 1
fi

# Procesar comando
case "${1:-help}" in
    clean)
        clean_tc
        ;;
    light)
        apply_tc 2 50 10 "Pérdida ligera (buena conexión)"
        ;;
    medium)
        apply_tc 5 100 20 "Pérdida media (conexión regular)"
        ;;
    heavy)
        apply_tc 10 150 30 "Pérdida fuerte (mala conexión)"
        ;;
    extreme)
        apply_tc 20 200 50 "Pérdida extrema (conexión muy mala)"
        ;;
    4g-good)
        apply_tc 1 40 15 "4G bueno"
        ;;
    4g-bad)
        apply_tc 8 120 40 "4G malo (similar a facultad)"
        ;;
    status)
        show_status
        ;;
    custom)
        custom_config
        ;;
    help|--help|-h)
        show_help
        ;;
    *)
        echo -e "${RED}Opción no reconocida: $1${NC}"
        show_help
        exit 1
        ;;
esac