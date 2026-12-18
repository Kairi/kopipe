import QtQuick
import Quickshell
import Quickshell.Io

Item {
    id: root

    property bool paused: false
    property bool daemonRunning: false
    property int itemCount: 0

    implicitWidth: labelRow.implicitWidth + 14
    implicitHeight: 24

    Process {
        id: statusProc
        command: ["kopipe", "status"]
        stdout: SplitParser {
            onRead: data => {
                if (data.indexOf("RUNNING") !== -1) {
                    root.daemonRunning = true;
                    root.paused = false;
                } else if (data.indexOf("PAUSED") !== -1) {
                    root.daemonRunning = true;
                    root.paused = true;
                } else if (data.indexOf("OFFLINE") !== -1) {
                    root.daemonRunning = false;
                    root.paused = false;
                }
                const match = data.match(/items=(\d+)/);
                if (match && match.length > 1) {
                    root.itemCount = parseInt(match[1], 10);
                }
            }
        }
    }

    Timer {
        interval: 4000
        running: true
        repeat: true
        triggeredOnStart: true
        onTriggered: statusProc.running = true
    }

    function runAction(args) {
        Quickshell.execDetached(args);
        refreshSoon.restart();
    }

    Timer {
        id: refreshSoon
        interval: 350
        repeat: false
        onTriggered: statusProc.running = true
    }

    Row {
        id: labelRow
        anchors.centerIn: parent
        spacing: 5

        Text {
            text: root.paused ? "󰅍" : "󰅌"
            font.pixelSize: 14
            opacity: root.daemonRunning ? (root.paused ? 0.55 : 1.0) : 0.4
            color: "#cdd6f4"
        }

        Text {
            visible: root.daemonRunning && root.itemCount > 0
            text: root.paused ? "paused" : String(root.itemCount)
            font.pixelSize: 11
            opacity: root.paused ? 0.6 : 0.85
            color: "#cdd6f4"
        }
    }

    MouseArea {
        anchors.fill: parent
        acceptedButtons: Qt.LeftButton | Qt.RightButton | Qt.MiddleButton
        cursorShape: Qt.PointingHandCursor
        onClicked: mouse => {
            if (mouse.button === Qt.LeftButton) {
                root.runAction(["kopipe", "toggle"]);
            } else if (mouse.button === Qt.RightButton) {
                root.runAction(["kopipe", root.paused ? "resume" : "pause"]);
            } else if (mouse.button === Qt.MiddleButton) {
                root.runAction(["kopipe", "pick-color", "--reopen-ui"]);
            }
        }
    }
}
