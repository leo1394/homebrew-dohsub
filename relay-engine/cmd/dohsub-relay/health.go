package main
import (
 "encoding/json"
 "errors"
 "io"
 "net"
 "syscall"
 "time"
 "os"
 "sync"
)
var outputLock sync.Mutex
func emit(value any){outputLock.Lock();defer outputLock.Unlock();json.NewEncoder(os.Stdout).Encode(value)}
func emitUpstream(state string){emit(struct{Event string `json:"event"`;State string `json:"upstream"`}{"upstream",state})}
type observedConn struct{net.Conn;verified bool;started time.Time;connectionID uint64;clientPort int}
func(c *observedConn)Read(p []byte)(int,error){
 n,err:=c.Conn.Read(p)
 if !c.verified{if n>0{c.verified=true;emitUpstream("verified")}else if err!=nil{emit(map[string]any{"event":"upstream","upstream":"io_failed","error_kind":firstReadError(err),"connection_id":c.connectionID,"engine_pid":os.Getpid(),"client_port":c.clientPort,"elapsed_ms":time.Since(c.started).Milliseconds()})}}
 return n,err
}

func firstReadError(err error)string{
 switch {
 case errors.Is(err,io.EOF):return "eof"
 case errors.Is(err,io.ErrUnexpectedEOF):return "unexpected_eof"
 case errors.Is(err,syscall.ECONNRESET):return "connection_reset"
 case errors.Is(err,net.ErrClosed),errors.Is(err,io.ErrClosedPipe):return "closed"
 case errors.Is(err,syscall.EPIPE):return "broken_pipe"
 default:return dialErrorKind(err)
 }
}
