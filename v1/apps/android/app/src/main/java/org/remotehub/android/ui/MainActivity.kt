package org.remotehub.android.ui

import android.Manifest
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import org.remotehub.android.core.AndroidSessionUiState
import org.remotehub.android.core.RemoteSessionController

object AndroidCopy {
    val tabs = listOf("遥控器", "语音")
    const val title = "10RemoteHub"
    const val onboardingTitle = "开启蓝牙遥控器服务"
    const val onboardingAccessibility = "开启无障碍服务以在蓝牙遥控器连接时接管滚动与返回等全局动作。"
    const val voiceComputer = "用手机麦克风"
    const val voiceRemote = "用遥控器麦克风（直连转文字上屏）"
}

class MainActivity : ComponentActivity() {
    private lateinit var sessionController: RemoteSessionController

    private val bluetoothPermissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestMultiplePermissions()
    ) {
        sessionController.refreshBondedDevices()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        sessionController = RemoteSessionController(this)
        if (sessionController.hasBluetoothConnectPermission()) {
            sessionController.refreshBondedDevices()
        }
        setContent {
            val sessionState by sessionController.uiState.collectAsState()
            MaterialTheme {
                RemoteHubAndroidApp(
                    sessionState = sessionState,
                    onOpenAccessibility = {
                        startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))
                    },
                    onRefreshBleDevices = {
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S &&
                            !sessionController.hasBluetoothConnectPermission()
                        ) {
                            bluetoothPermissionLauncher.launch(
                                arrayOf(
                                    Manifest.permission.BLUETOOTH_CONNECT,
                                    Manifest.permission.BLUETOOTH_SCAN,
                                )
                            )
                        } else {
                            sessionController.refreshBondedDevices()
                        }
                    },
                    onConnectBleDevice = { address -> sessionController.connectByAddress(address) },
                    onDisconnectBle = { sessionController.disconnect() },
                    onToggleRemoteMic = { enabled -> sessionController.setUseRemoteMic(enabled) },
                    onSaveAsrConfig = { url, key, model ->
                        sessionController.updateAsrConfig(url, key, model)
                    },
                )
            }
        }
    }

    override fun onDestroy() {
        sessionController.close()
        super.onDestroy()
    }
}

@Composable
fun RemoteHubAndroidApp(
    sessionState: AndroidSessionUiState,
    onOpenAccessibility: () -> Unit,
    onRefreshBleDevices: () -> Unit,
    onConnectBleDevice: (String) -> Unit,
    onDisconnectBle: () -> Unit,
    onToggleRemoteMic: (Boolean) -> Unit,
    onSaveAsrConfig: (apiBaseUrl: String, apiKey: String, model: String) -> Unit,
) {
    var selectedTab by remember { mutableIntStateOf(0) }
    var asrUrlDraft by remember(sessionState.asrApiBaseUrl) { mutableStateOf(sessionState.asrApiBaseUrl) }
    var asrKeyDraft by remember(sessionState.asrApiKey) { mutableStateOf(sessionState.asrApiKey) }
    var asrModelDraft by remember(sessionState.asrModel) { mutableStateOf(sessionState.asrModel) }
    var showApiKey by remember { mutableStateOf(false) }
    val scrollState = rememberScrollState()

    Scaffold(
        bottomBar = {
            NavigationBar {
                AndroidCopy.tabs.forEachIndexed { idx, label ->
                    NavigationBarItem(
                        selected = selectedTab == idx,
                        onClick = { selectedTab = idx },
                        icon = {},
                        label = { Text(label) },
                    )
                }
            }
        }
    ) { padding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(padding)
                .verticalScroll(scrollState)
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Text(AndroidCopy.title, style = MaterialTheme.typography.headlineSmall)

            when (selectedTab) {
                0 -> {
                    Card(modifier = Modifier.fillMaxWidth()) {
                        Column(
                            modifier = Modifier.padding(16.dp),
                            verticalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Text(AndroidCopy.onboardingTitle, style = MaterialTheme.typography.titleMedium)
                            Text(AndroidCopy.onboardingAccessibility, style = MaterialTheme.typography.bodyMedium)
                            Button(onClick = onOpenAccessibility) { Text("去开启无障碍") }
                        }
                    }
                    Card(modifier = Modifier.fillMaxWidth()) {
                        Column(
                            modifier = Modifier.padding(16.dp),
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            Text("连接状态", style = MaterialTheme.typography.titleMedium)
                            Text(sessionState.statusMessage, style = MaterialTheme.typography.bodyMedium)
                            if (sessionState.lastKeyAction.isNotEmpty()) {
                                Text(
                                    "最近按键：${sessionState.lastKeyAction}",
                                    style = MaterialTheme.typography.bodySmall,
                                )
                            }
                            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                Button(onClick = onRefreshBleDevices) { Text("扫描已配对遥控器") }
                                if (sessionState.bleConnected) {
                                    OutlinedButton(onClick = onDisconnectBle) { Text("断开连接") }
                                }
                            }
                            // Render every paired device in the scrollable container (R7-22).
                            for ((addr, name) in sessionState.bondedDevices) {
                                OutlinedButton(
                                    onClick = { onConnectBleDevice(addr) },
                                    modifier = Modifier.fillMaxWidth(),
                                ) {
                                    Text("连接：$name")
                                }
                            }
                        }
                    }
                }
                else -> {
                    Card(modifier = Modifier.fillMaxWidth()) {
                        Column(
                            modifier = Modifier.padding(16.dp),
                            verticalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Text("语音来源", style = MaterialTheme.typography.titleMedium)
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(
                                    if (sessionState.useRemoteMic) AndroidCopy.voiceRemote
                                    else AndroidCopy.voiceComputer
                                )
                                Switch(
                                    checked = sessionState.useRemoteMic,
                                    onCheckedChange = onToggleRemoteMic,
                                )
                            }
                            Text(
                                if (sessionState.voiceReady) {
                                    "遥控器语音通道已就绪，按住遥控器语音键说话即可通过输入法上屏。"
                                } else {
                                    "支持兼容语音转写接口，连接遥控器并填写下方转写地址后即可直连转文字上屏。"
                                }
                            )
                            OutlinedTextField(
                                value = asrUrlDraft,
                                onValueChange = { asrUrlDraft = it },
                                label = { Text("语音转写接口地址") },
                                placeholder = { Text("https://api.example.com/v1") },
                                singleLine = true,
                                modifier = Modifier.fillMaxWidth(),
                            )
                            // Mask saved API key by default with an explicit reveal toggle (R9-12).
                            OutlinedTextField(
                                value = asrKeyDraft,
                                onValueChange = { asrKeyDraft = it },
                                label = { Text("接口密钥（可选）") },
                                singleLine = true,
                                visualTransformation = if (showApiKey) {
                                    VisualTransformation.None
                                } else {
                                    PasswordVisualTransformation()
                                },
                                trailingIcon = {
                                    TextButton(onClick = { showApiKey = !showApiKey }) {
                                        Text(if (showApiKey) "隐藏" else "显示")
                                    }
                                },
                                modifier = Modifier.fillMaxWidth(),
                            )
                            OutlinedTextField(
                                value = asrModelDraft,
                                onValueChange = { asrModelDraft = it },
                                label = { Text("转写模型名称") },
                                singleLine = true,
                                modifier = Modifier.fillMaxWidth(),
                            )
                            Button(
                                onClick = {
                                    onSaveAsrConfig(asrUrlDraft, asrKeyDraft, asrModelDraft)
                                },
                            ) {
                                Text("保存语音接口设置")
                            }
                            Text(sessionState.statusMessage, style = MaterialTheme.typography.bodySmall)
                            if (sessionState.lastCommittedText.isNotEmpty()) {
                                Text("最近识别：${sessionState.lastCommittedText}")
                            }
                        }
                    }
                }
            }
        }
    }
}
